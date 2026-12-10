//! The supervisor: authenticated control and individually leased shell sessions.
//!
//! It runs on the host in the user's session, outside every app sandbox: the only thing
//! here that holds `unshare` and `mount`, and it hands none of that to the guest (see the
//! trust boundary in [`crate::lib`](crate)). It resolves the record and its images, makes
//! the guest's network namespace and filter, starts the broker, then spawns `bwrap` and
//! restarts it if asked.
//!
//! An app cannot build a namespace, so Terminal's engine asks for a guest instead:
//! `tilo-ush serve` listens on a socket `tilo-launcher` passes every app, and one line of
//! JSON naming a [`Target`] gets back a pty master over `SCM_RIGHTS` — a terminal, never a
//! namespace or a capability.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::fd::FromRawFd;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, OwnedFd, RawFd};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pub(crate) use crate::home::seed_guest_home;
use tilo_clock::unix_now;
use tilo_egress::{Egress, EgressOptions, Netns, spawn_egress};
use tilo_environment::{Environment, Target, ToolBuilder, is_record_key};

use crate::audit::AuditLog;
use crate::broker::{Broker, BrokerState, EnvironmentHandle};
use crate::guest::{GuestPlan, GuestUser};
use crate::images::Images;
use crate::policy::Policy;
use crate::records::Records;
use crate::store::Store;

mod hosted_terminal;
mod session_end;
use hosted_terminal::serve_hosted;
use session_end::{EndReport, EndWatch, GuestEnd, watch_setup};

#[derive(Debug, Clone)]
pub struct SessionOptions {
    pub environment: Option<String>,
    pub command: Vec<String>,
    pub term: String,
    pub host_root: PathBuf,
    pub verbose: bool,
    pub marks_key: Option<String>,
    pub editor: Option<Arc<tilo_process::editor::Socket>>,
    pub terminal: Option<Arc<OwnedFd>>,
    pub mcp_server: Option<PathBuf>,
    /// On a host that serves other people's workspaces: the workspace's
    /// own VM runs the session's programs, not a guest on this kernel
    /// ([`crate::hosted_vm`]). Set from the host's environment.
    pub hosted_vm: Option<crate::hosted_vm::HostedTarget>,
}

impl Default for SessionOptions {
    fn default() -> Self {
        Self {
            environment: None,
            command: Vec::new(),
            term: std::env::var("TERM").unwrap_or_else(|_| "xterm-256color".into()),
            host_root: PathBuf::from("/"),
            verbose: false,
            marks_key: None,
            editor: None,
            terminal: None,
            mcp_server: None,
            hosted_vm: crate::hosted_vm::HostedTarget::from_env(),
        }
    }
}

const SANDBOX_SETUP_FAILED: &str = "\
ush: the shell's sandbox could not be set up, so no shell started;
ush: the setup error is above.";

/// The first line of every reason a session's sandbox was not built.
const NOT_STARTED: &str = "ush: the shell's sandbox could not be set up, so no shell started";

/// How this machine wires a guest's egress. The resolvers and `pasta` come
/// from the machine; three variables exist for the integration tests, which
/// fake the outside world on loopback:
///
/// - `TILO_USH_RESOLVER` — resolvers (`ip:port`, comma-separated) instead of
///   the machine's `resolv.conf`;
/// - `TILO_USH_EGRESS_MAP_HOST_LOOPBACK` — an address the guest reaches the
///   host's loopback at;
/// - `TILO_USH_EGRESS_REFUSE_NETFILTER=1` — act as if the kernel refused the
///   packet filter, to prove the session then does not start.
pub fn egress_options(host_root: &Path) -> EgressOptions {
    let mut options = EgressOptions::from_host(host_root);
    if let Some(list) = std::env::var_os("TILO_USH_RESOLVER") {
        options.upstream = list
            .to_string_lossy()
            .split(',')
            .filter_map(|a| a.trim().parse().ok())
            .collect();
    }
    if let Some(addr) = std::env::var_os("TILO_USH_EGRESS_MAP_HOST_LOOPBACK") {
        options.map_host_loopback = addr.to_string_lossy().parse().ok();
    }
    options.refuse_netfilter =
        std::env::var_os("TILO_USH_EGRESS_REFUSE_NETFILTER").is_some_and(|v| v == "1");
    options
}

/// Where the runtime's own binary is, as the supervisor sees it. `current_exe` rather
/// than a constant: the guest must run the same build that built its confinement, which
/// in a dev tree is under `target/`.
///
/// # Errors
///
/// When `TILO_USH_BIN` is unset and [`std::env::current_exe`] cannot resolve the running
/// binary.
pub fn runtime_binary() -> std::io::Result<PathBuf> {
    if let Some(explicit) = std::env::var_os("TILO_USH_BIN") {
        return Ok(PathBuf::from(explicit));
    }
    std::env::current_exe()
}

pub struct Session {
    pub store: Store,
    pub opts: SessionOptions,
    pub session_id: String,
    pub images: Arc<dyn Images>,
    pub builder: Arc<dyn ToolBuilder>,
}

#[derive(Debug, Clone)]
pub struct Resolved {
    pub key: String,
    pub environment: Environment,
    pub images: Vec<(String, PathBuf)>,
}

impl Session {
    pub fn new(
        store: Store,
        opts: SessionOptions,
        images: Arc<dyn Images>,
        builder: Arc<dyn ToolBuilder>,
    ) -> Self {
        Self {
            store,
            opts,
            session_id: uuid::Uuid::new_v4().simple().to_string(),
            images,
            builder,
        }
    }

    pub(crate) fn records(&self) -> Records {
        Records::of(&self.store)
    }

    pub(crate) fn environment_id(&self, key: &str) -> String {
        format!("{}/{key}", self.store.workspace_id())
    }

    pub(crate) fn workspace_env(&self, key: &str) -> Vec<(String, String)> {
        vec![
            (
                crate::workspace::WORKSPACE_ENV.to_owned(),
                self.store.workspace_id().to_string(),
            ),
            (
                crate::workspace::ENVIRONMENT_ENV.to_owned(),
                self.environment_id(key),
            ),
        ]
    }

    /// The environment this session names, as the record stands now, with
    /// every image resolved to its tree.
    ///
    /// # Errors
    ///
    /// Returns an error when the record cannot be resolved (see
    /// [`Records::resolve`]) or an image is not available.
    pub fn resolve(&self) -> anyhow::Result<Resolved> {
        let (key, environment) = self.resolve_record()?;
        let arch = tilo_environment::host_arch();
        let runtime = environment
            .runtime_image(arch)
            .map_err(anyhow::Error::msg)?;
        let mut images = Vec::new();
        let mut environment = environment;
        let tools = environment.tools.clone();
        for tool in tools.iter().rev() {
            let label = format!("tool ({})", tool.packages.join(", "));
            let id = match self.tool_image(tool, &runtime) {
                Ok(id) => id,
                Err(missing) => {
                    // No usable image for this architecture yet: build it here,
                    // for the same packages on this node's image of the
                    // runtime, and record it so the next session is a hit.
                    eprintln!("ush: {missing}; building it for {arch}…");
                    let id = self
                        .builder
                        .build(&runtime, &tool.packages, &mut std::io::stderr())
                        .map_err(|e| anyhow::anyhow!("{missing}, and {e}"))?;
                    environment = self.records().apply(
                        &key,
                        Environment::ADD_TOOL.with((
                            tool.packages.clone(),
                            arch.to_owned(),
                            id.to_string(),
                        )),
                    )?;
                    id
                }
            };
            let tree = self.images.tree(&id).map_err(anyhow::Error::msg)?;
            images.push((format!("{label} {id}"), tree));
        }
        if !self.images.is_local(&runtime) {
            // Stderr is the session's terminal: the person sees why there is
            // no prompt yet, instead of a pane that only echoes their keys.
            eprintln!("ush: preparing this environment's runtime for its first use…");
        }
        let tree = self.images.tree(&runtime).map_err(anyhow::Error::msg)?;
        images.push((
            format!("runtime {} {runtime}", environment.runtime.release),
            tree,
        ));
        Ok(Resolved {
            key,
            environment,
            images,
        })
    }

    fn tool_image(
        &self,
        tool: &tilo_environment::ToolRef,
        runtime: &tilo_environment::PackageId,
    ) -> Result<tilo_environment::PackageId, String> {
        let arch = tilo_environment::host_arch();
        let id = tool
            .image(arch)?
            .ok_or_else(|| format!("{} has no image for {arch}", tool.packages.join(", ")))?;
        self.images.check_tool(&id, runtime)?;
        self.images.tree(&id)?;
        Ok(id)
    }

    /// Build the plan for this session: everything the guest will be is decided
    /// here, from the record and the store — never from anything the guest said.
    ///
    /// # Errors
    ///
    /// Returns an error if the runtime binary's own path cannot be resolved
    /// (see [`runtime_binary`]).
    pub fn plan(
        &self,
        resolved: &Resolved,
        broker_socket: PathBuf,
        seccomp_blob: PathBuf,
    ) -> std::io::Result<GuestPlan> {
        let policy = Policy::new(resolved.environment.grants.clone());
        let now = Some(unix_now());
        let session_dir = self.store.session_dir(&self.session_id);
        let user = GuestUser::current();
        let (home, guest_home, home_by_grants) =
            crate::home::guest_home(resolved, &self.store, &session_dir, &user);
        let images: Vec<PathBuf> = resolved.images.iter().map(|(_, p)| p.clone()).collect();
        // Resolved, as a grant names its directory: `bwrap` mounts through
        // the real path, and a grant of the home must still find the store
        // under it.
        let canonical = |p: &Path| p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        let runtime_bin = runtime_binary()?;
        let helper_runtime = crate::helper_runtime::HelperRuntime::resolve(&runtime_bin)?;
        Ok(GuestPlan {
            shell: crate::shell_host::guest_shell_path(),
            images,
            host_root: self.opts.host_root.clone(),
            session_dir,
            var_dir: self.store.environment_var(&resolved.key),
            home,
            guest_home,
            home_by_grants,
            user,
            environment: resolved.environment.name.clone(),
            masked: vec![canonical(self.store.root())],
            trusted_dirs: policy.trusted_dirs(now),
            readable_dirs: policy.readable_dirs(now),
            grant_root: self.store.grant_root().map(Path::to_path_buf),
            runtime_bin,
            helper_runtime,
            linux_vm_commands: crate::linux_vm_commands(),
            broker_socket,
            seccomp_blob,
            command: self.opts.command.clone(),
            term: self.opts.term.clone(),
            env: self.workspace_env(&resolved.key),
            resolver: None,
            terminal: None,
            control: None,
            mcp_server: self.opts.mcp_server.clone(),
        })
    }

    /// The guest's network: a namespace of its own and egress for the
    /// record's `NetHost` grants. Fails closed — a policy that cannot be
    /// enforced is an error, never an open network.
    pub fn network(&self, resolved: &Resolved) -> anyhow::Result<(Netns, Egress)> {
        let netns = Netns::create()
            .map_err(|e| anyhow::anyhow!("{NOT_STARTED}:\nush: its network namespace: {e}"))?;
        let policy = Policy::new(resolved.environment.grants.clone()).egress(Some(unix_now()));
        if self.opts.verbose {
            eprintln!("ush: network: {}", describe_policy(&policy));
        }
        let egress = spawn_egress(&netns, policy, &egress_options(&self.opts.host_root))
            .map_err(|e| anyhow::anyhow!("{NOT_STARTED}:\nush: {e}"))?;
        Ok((netns, egress))
    }

    pub fn run(&mut self) -> anyhow::Result<i32> {
        if self.opts.command.is_empty() {
            return self.run_tilo_side(None);
        }
        self.store.ensure()?;
        let resolved = self.resolve()?;
        let socket = crate::mcp_server::open_for(
            &self.store,
            &self.environment_id(&resolved.key),
            &resolved.environment,
        );
        self.opts.mcp_server = socket.as_ref().map(|socket| socket.path().to_path_buf());
        let session_dir = self.store.session_dir(&self.session_id);
        std::fs::create_dir_all(&session_dir)?;
        let outcome = self.run_guest(&resolved, &session_dir);
        drop(socket);
        crate::guest::remove_dir_all_forced(&session_dir);
        outcome
    }

    pub(crate) fn broker_state(
        &self,
        resolved: &Resolved,
        egress: Option<Arc<tilo_egress::Egress>>,
    ) -> BrokerState {
        BrokerState {
            session_id: self.session_id.clone(),
            environment: EnvironmentHandle {
                var_dir: self.store.environment_var(&resolved.key),
                records: self.records(),
                key: resolved.key.clone(),
                built_from: resolved.environment.clone(),
            },
            audit: AuditLog::at(self.store.audit_dir()),
            restart_requested: false,
            host_root: self.opts.host_root.clone(),
            images: resolved.images.clone(),
            builder: Arc::clone(&self.builder),
            landlock: "installed by the guest at startup".into(),
            egress,
            person: crate::host::signed_in_person(),
            device: crate::host::this_device(),
        }
    }

    fn run_guest(&self, resolved: &Resolved, session_dir: &Path) -> anyhow::Result<i32> {
        // Before anything else: a guest whose network cannot be confined as
        // its record says does not start.
        let (netns, egress) = self.network(resolved)?;
        let egress = Arc::new(egress);
        let seccomp_blob = crate::seccomp::write_guest_filter(session_dir)?;
        let broker_socket = session_dir.join("broker.sock");
        let broker = Broker::start(
            broker_socket.clone(),
            self.broker_state(resolved, Some(Arc::clone(&egress))),
        )?;

        let mut plan = self.plan(resolved, broker_socket, seccomp_blob)?;
        plan.resolver = Some(egress.resolv_conf().to_owned());
        plan.prepare()?;
        if !plan.home_by_grants {
            seed_guest_home(&plan.guest_home)?;
        }

        if self.opts.verbose {
            let argv = crate::guest::build_argv(&plan, None);
            eprintln!(
                "ush: {}",
                argv.iter()
                    .map(|a| a.to_string_lossy().into_owned())
                    .collect::<Vec<_>>()
                    .join(" ")
            );
        }

        // The guest's first process is this binary again, so it can install Landlock
        // inside the namespace — using the paths the guest itself will use.
        let user_command = std::mem::take(&mut plan.command);
        let mut command = plan.helper_runtime.as_ref().map_or_else(
            || vec![format!("{}/tilo-ush", crate::GUEST_BIN_DIR)],
            crate::helper_runtime::HelperRuntime::entry,
        );
        command.push("guest-init".into());
        if self.opts.terminal.is_some() {
            command.extend([
                crate::setup::TERMINAL_FD_ARG.to_owned(),
                crate::setup::TERMINAL_FD.to_string(),
            ]);
        }
        command.push("--".into());
        command.extend(user_command);
        plan.command = command;
        plan.terminal.clone_from(&self.opts.terminal);

        let mut child = crate::guest::spawn(&plan, Some(&netns))?;
        let status = child.wait()?;
        let code = status.code().unwrap_or(1);
        if code != 0 && !broker.guest_connected() {
            if self.opts.terminal.is_some() {
                anyhow::bail!("{NOT_STARTED}");
            }
            eprintln!("{SANDBOX_SETUP_FAILED}");
        }
        drop(broker);
        drop(egress);
        drop(netns);
        Ok(code)
    }
}

fn describe_policy(policy: &tilo_egress::EgressPolicy) -> String {
    match policy {
        tilo_egress::EgressPolicy::Any => "unrestricted (a * grant)".into(),
        tilo_egress::EgressPolicy::Hosts(hosts) if hosts.is_empty() => {
            "none (no host is granted)".into()
        }
        p @ tilo_egress::EgressPolicy::Hosts(_) => format!("only {}", p.describe().join(", ")),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum ServeRequest {
    OpenSession {
        #[serde(default)]
        target: Target,
        #[serde(default = "default_cols")]
        cols: u16,
        #[serde(default = "default_rows")]
        rows: u16,
        #[serde(default)]
        term: Option<String>,
        /// A program to run in the guest instead of the interactive shell.
        /// It runs with exactly the guest's confinement, so asking for one
        /// grants nothing a user typing it at the prompt would not have.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        command: Vec<String>,
        /// Who asked the app for this session. Agents never reach
        /// [`Target::Host`].
        #[serde(default)]
        requested_by: crate::host::RequestedBy,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        commands: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        editor_protocol: Option<u8>,
        /// Explicit opt-in: before a session's lease closes, tell the app on
        /// it how the session ended (`EndReport`): its shell exited, or its
        /// guest could not be set up. Existing clients get a lease that only
        /// closes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        end_report: bool,
        /// The Terminal session record the window shows, by its route: in a workspace a
        /// server hosts, the session whose shell runs there.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        record: Option<String>,
        /// The session where a hosted workspace's shell runs to come back to, by the id an
        /// earlier open answered ([`ServeResponse::Session::host_session`]).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host_session: Option<String>,
    },
    ListEnvironments,
    /// How long the person allows Terminal's Host target, `None` once they
    /// took it back: the session hands their answer whenever it changes. Only
    /// a caller outside every app sandbox — the session — may hand it.
    AllowHost {
        expiry: Option<tilo_action_types::Lifetime>,
    },
    CreateEnvironment {
        name: String,
    },
    EnvironmentAction {
        record: String,
        action: String,
        #[serde(default)]
        args: serde_json::Value,
    },
    /// Branch the environments of the request's workspace into the workspace
    /// `into`, a branch of it the person made ([`crate::branch`]). Only the
    /// session may ask: an app names no workspace but its own.
    BranchWorkspace {
        into: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct EnvironmentEntry {
    pub key: String,
    pub name: String,
    pub tools: Vec<String>,
    pub grants: Vec<(String, bool)>,
}

impl EnvironmentEntry {
    fn of(key: &str, env: &Environment) -> Self {
        let policy = Policy::new(env.grants.clone());
        let now = Some(unix_now());
        let writable = policy.trusted_dirs(now);
        let mut grants: Vec<(String, bool)> = writable
            .iter()
            .map(|dir| (dir.display().to_string(), true))
            .collect();
        grants.extend(
            policy
                .readable_dirs(now)
                .iter()
                .map(|dir| (dir.display().to_string(), false)),
        );
        Self {
            key: key.to_owned(),
            name: env.name.clone(),
            tools: env
                .tools
                .iter()
                .flat_map(|tool| tool.packages.iter().cloned())
                .collect(),
            grants,
        }
    }
}

fn default_cols() -> u16 {
    80
}
fn default_rows() -> u16 {
    24
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "result", rename_all = "kebab-case")]
pub enum ServeResponse {
    Session {
        session: String,
        environment: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        commands: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        editor_protocol: Option<u8>,
        /// The session's shell runs where a server runs the workspace's: the host's session
        /// it is, to come back to after the connection is lost.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        host_session: Option<String>,
    },
    Denied {
        reason: String,
    },
    /// The device's own shell needs the person's allow first. Everything
    /// else about the request was acceptable, so asking makes sense.
    HostNotAllowed {
        reason: String,
    },
    /// The environment cannot be built here: no `env-runtime` image is
    /// installed to make the default environment from. The connection stays
    /// open for another request, so the app can offer the device's own shell
    /// instead.
    NoRuntime {
        reason: String,
    },
    Environments {
        environments: Vec<EnvironmentEntry>,
        /// The record a create just made, by its key, so the caller names it without reading
        /// the list again for the one it did not see before.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        created: Option<String>,
    },
    Allowed,
    Branched {
        #[serde(flatten)]
        branched: crate::branch::Branched,
    },
    /// The workspace's host is asked for the session's shell, which may wait for the person
    /// to allow it on their devices: the session or the refusal follows on the connection.
    Waiting,
}

/// Decide one request: the environment record it names (`None` for the
/// default). Pure, so the check can be tested without a pty.
pub fn decide_serve(req: &ServeRequest) -> Result<Option<String>, String> {
    let ServeRequest::OpenSession { target, .. } = req else {
        return Err("not a session request".into());
    };
    match target {
        Target::Host => Err(
            "not available as an environment: the host target (your own login shell) \
             is decided by the host check"
                .into(),
        ),
        Target::Workspace => {
            Err("not available as an environment: the workspace's own shell is the daemon's".into())
        }
        Target::Environment { record: None, .. } => Ok(None),
        Target::Environment {
            record: Some(record),
            ..
        } if is_record_key(record) => Ok(Some(record.clone())),
        Target::Environment {
            record: Some(record),
            ..
        } => Err(format!("{record:?} does not name an environment record")),
    }
}

/// Listen for apps and hand out guests.
///
/// # Errors
///
/// Returns an error if the store cannot be prepared, the socket path's
/// parent cannot be created, the socket cannot be bound, or its permissions
/// cannot be set to owner-only.
pub fn serve(socket: &Path, store: &Store, host_root: &Path) -> anyhow::Result<()> {
    store.ensure()?;
    // Invalid activation addressed to this process is fatal: unlinking and
    // rebinding would race queued clients and could replace an endpoint
    // systemd already exposed.
    // SAFETY: called from the `tilo-ush serve` main thread before it spawns
    // any connection thread; nothing else has started a thread.
    let activated = unsafe { tilo_files::native::private::activated_socket(socket)? };
    let listener = if let Some(listener) = activated {
        listener
    } else {
        if let Some(parent) = socket.parent() {
            std::fs::create_dir_all(parent)?;
        }
        tilo_files::native::private::bind_socket(socket)?
    };
    tracing::info!(socket = %socket.display(), "ush: serving guests");
    crate::runtime_import::start(store);

    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        let store = store.clone();
        let host_root = host_root.to_path_buf();
        std::thread::spawn(move || {
            if let Err(e) = serve_one(&stream, &store, &host_root) {
                tracing::warn!(error = %e, "ush: serve failed");
            }
        });
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Served {
    /// Answered for good: a session ran, or the request was not one to retry.
    Done,
    Refused,
    Malformed,
}

pub const SERVICE_PROTOCOL: u16 = 2;
const MAX_ACTIVE_SESSIONS: usize = 8;
const MAX_SERVICE_LINE: u64 = 4096;

struct SessionTransport {
    active: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

/// One app's control connection: it opens with a hello naming
/// [`SERVICE_PROTOCOL`], then asks as often as it likes, each session on a
/// lease of its own.
fn serve_one(stream: &UnixStream, store: &Store, host_root: &Path) -> anyhow::Result<()> {
    #[derive(serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    struct Hello {
        op: String,
        protocol: u16,
    }
    let mut writer = stream.try_clone()?;
    let mut raw = stream.try_clone()?;
    let (caller, launched, carried) = crate::host::read_handoff(&mut raw)?;
    let mut reader = BufReader::new(std::io::Cursor::new(carried).chain(raw));
    let transport = SessionTransport {
        active: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
    };
    let mut negotiated = false;
    loop {
        let mut line = String::new();
        if reader
            .by_ref()
            .take(MAX_SERVICE_LINE + 1)
            .read_line(&mut line)?
            == 0
        {
            return Ok(());
        }
        anyhow::ensure!(
            u64::try_from(line.len())? <= MAX_SERVICE_LINE,
            "ush request exceeds its bound"
        );
        if !negotiated {
            let hello = serde_json::from_str::<Hello>(&line)
                .ok()
                .filter(|hello| hello.op == "hello" && hello.protocol == SERVICE_PROTOCOL);
            if hello.is_none() {
                reply(
                    &mut writer,
                    &ServeResponse::Denied {
                        reason: format!(
                            "a connection opens with a hello for ush control protocol {SERVICE_PROTOCOL}"
                        ),
                    },
                    None,
                )?;
                return Ok(());
            }
            negotiated = true;
            writer.write_all(b"{\"result\":\"ready\",\"protocol\":2}\n")?;
            writer.flush()?;
            continue;
        }
        let served = serve_request(
            &transport,
            &mut writer,
            store,
            host_root,
            (&caller, launched.as_deref()),
            &line,
        )?;
        if served == Served::Malformed {
            return Ok(());
        }
    }
}

fn session_limit_reached(
    transport: &SessionTransport,
    writer: &mut UnixStream,
) -> anyhow::Result<bool> {
    if transport.active.load(std::sync::atomic::Ordering::Acquire) < MAX_ACTIVE_SESSIONS {
        return Ok(false);
    }
    reply(
        writer,
        &ServeResponse::Denied {
            reason: "this window has reached its active session limit".into(),
        },
        None,
    )?;
    Ok(true)
}

fn parse_service_request(
    writer: &mut UnixStream,
    line: &str,
) -> anyhow::Result<Option<ServeRequest>> {
    match serde_json::from_str(line) {
        Ok(request) => Ok(Some(request)),
        Err(error) => {
            reply(
                writer,
                &ServeResponse::Denied {
                    reason: format!("malformed request: {error}"),
                },
                None,
            )?;
            Ok(None)
        }
    }
}

#[derive(Debug, Default, serde::Deserialize)]
struct RequestScope {
    #[serde(default)]
    callback: Option<crate::store::Callback>,
    #[serde(default)]
    workspace: Option<String>,
}

fn serve_request(
    transport: &SessionTransport,
    writer: &mut UnixStream,
    store: &Store,
    host_root: &Path,
    (caller, launched): (&crate::host::Caller, Option<&str>),
    line: &str,
) -> anyhow::Result<Served> {
    let Some(req) = parse_service_request(writer, line)? else {
        return Ok(Served::Malformed);
    };
    let scope = serde_json::from_str::<RequestScope>(line)?;
    let asked = scope.workspace;
    // The app the session's shell acts as: the one the launcher wrote on the connection, or
    // Terminal for a caller outside every sandbox (the daemon's line, the in-process Terminal).
    let app = caller.app_id().to_owned();
    let store = &match crate::workspace::scope_of(caller, launched, asked.as_deref()) {
        Ok(workspace) => {
            let mut scoped = store.for_workspace(&workspace);
            scoped.callback = scope.callback;
            scoped
        }
        Err(reason) => {
            AuditLog::at(store.audit_dir()).append(
                &crate::audit::AuditEntry::new("serve", "-", "workspace", false).because(&reason),
            );
            reply(writer, &ServeResponse::Denied { reason }, None)?;
            return Ok(Served::Refused);
        }
    };
    // One app's connection holds a bounded number of sessions; the daemon's one connection
    // carries every app's, each app held to that bound on its own line.
    if matches!(req, ServeRequest::OpenSession { .. })
        && matches!(caller, crate::host::Caller::App(_))
        && session_limit_reached(transport, writer)?
    {
        return Ok(Served::Refused);
    }
    match &req {
        ServeRequest::ListEnvironments
        | ServeRequest::CreateEnvironment { .. }
        | ServeRequest::EnvironmentAction { .. } => {
            let response = match directory(&req, store) {
                Ok((environments, created)) => ServeResponse::Environments {
                    environments,
                    created,
                },
                Err(reason) => ServeResponse::Denied { reason },
            };
            reply(writer, &response, None)?;
            return Ok(Served::Done);
        }
        ServeRequest::OpenSession {
            target: Target::Host,
            ..
        } => return serve_host(transport, writer, store, (caller, &app), &req),
        ServeRequest::AllowHost { expiry } => {
            reply(writer, &allow_host(caller, *expiry), None)?;
            return Ok(Served::Done);
        }
        ServeRequest::BranchWorkspace { into } => {
            reply(writer, &branch_workspace(caller, store, into), None)?;
            return Ok(Served::Done);
        }
        ServeRequest::OpenSession { .. } => {}
    }
    let environment = match decide_serve(&req) {
        Ok(e) => e,
        Err(reason) => {
            AuditLog::at(store.audit_dir()).append(
                &crate::audit::AuditEntry::new("serve", "-", "open-session", false)
                    .because(&reason),
            );
            reply(writer, &ServeResponse::Denied { reason }, None)?;
            return Ok(Served::Refused);
        }
    };
    serve_guest_session(
        transport,
        writer,
        (store, &app),
        host_root,
        req,
        environment.as_deref(),
    )
}

fn serve_guest_session(
    transport: &SessionTransport,
    writer: &mut UnixStream,
    (store, app): (&Store, &str),
    host_root: &Path,
    req: ServeRequest,
    environment: Option<&str>,
) -> anyhow::Result<Served> {
    let record = environment
        .unwrap_or(tilo_environment::DEFAULT_RECORD)
        .to_owned();

    // A workspace a server hosts runs its default session's shell where the server runs it,
    // never on this device: whether this device could build an environment is no matter.
    if environment.is_none()
        && let Some(served) = serve_hosted(transport, writer, store, &req)?
    {
        return Ok(served);
    }

    // The record must resolve before a terminal is handed out: a guest that
    // cannot be built would print why on its pty and exit, leaving the app a
    // dead pane and no chance to offer anything else.
    if refused_unbuildable(writer, store, environment, &record)? {
        return Ok(Served::Refused);
    }

    open_environment(
        transport,
        writer,
        (store, app),
        host_root,
        environment,
        &record,
        req,
    )
}

fn open_environment(
    transport: &SessionTransport,
    writer: &UnixStream,
    (store, app): (&Store, &str),
    host_root: &Path,
    environment: Option<&str>,
    record: &str,
    req: ServeRequest,
) -> anyhow::Result<Served> {
    let record = record.to_owned();
    let ServeRequest::OpenSession {
        cols,
        rows,
        term,
        command,
        commands,
        editor_protocol,
        end_report,
        ..
    } = req
    else {
        return Ok(Served::Done);
    };
    let commands =
        commands.filter(|key| command.is_empty() && crate::command_marks::valid_key(key));
    let (master, slave) = open_pty(cols, rows)?;
    let editor = if editor_protocol == Some(tilo_process::editor::VERSION) && command.is_empty() {
        Some(tilo_process::editor::Socket::pair()?)
    } else {
        None
    };

    let id = uuid::Uuid::new_v4().simple().to_string();
    AuditLog::at(store.audit_dir()).append(&crate::audit::AuditEntry::new(
        &id,
        &record,
        "open-session",
        true,
    ));
    let Ok(endpoint) = shell_endpoint(writer, store, app, &id)? else {
        return Ok(Served::Refused);
    };
    let launch = Launch {
        store,
        environment,
        term: term.as_deref().unwrap_or("xterm-256color"),
        host_root,
        command: &command,
        commands: commands.as_deref(),
        editor: editor.as_ref().map(|(_, supervisor)| supervisor),
        daemon: endpoint
            .as_ref()
            .map(crate::shell_record::ShellEndpoint::path),
    };

    // The guest gets the slave as its stdio; the app gets the master. A *child
    // process*, not a thread: attaching a pty means `dup2` onto fds 0/1/2 and
    // `setsid`, both process-wide — on a thread that would steal the
    // supervisor's own stdio and controlling terminal (and under a test harness, the harness's).
    let (mut child, diagnostics) = spawn_attached(&launch, &slave)?;
    // The child already holds its own clones for stdio, so the original can
    // close as soon as the spawn is done.
    drop(slave);
    if !shell_recorded(writer, store, app, &mut child, &id)? {
        return Ok(Served::Refused);
    }
    let session_id = id.clone();
    hand_off_session(
        transport,
        writer,
        store,
        &ServeResponse::Session {
            session: id,
            environment: record,
            commands: commands.is_some(),
            editor_protocol: editor.as_ref().map(|_| tilo_process::editor::VERSION),
            host_session: None,
        },
        (master, child, endpoint),
        editor.map(|(app, _)| app),
        || {
            Some(EndWatch {
                ended: watch_setup(diagnostics, session_id),
                report: end_report,
            })
        },
    )?;
    Ok(Served::Done)
}

struct PendingSessionChild(Option<std::process::Child>);

impl PendingSessionChild {
    fn transfer(&mut self) -> anyhow::Result<std::process::Child> {
        self.0
            .take()
            .ok_or_else(|| anyhow::anyhow!("session child was already transferred"))
    }
}

impl Drop for PendingSessionChild {
    fn drop(&mut self) {
        if let Some(child) = &mut self.0 {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn hand_off_session(
    transport: &SessionTransport,
    writer: &UnixStream,
    store: &Store,
    response: &ServeResponse,
    (master, child, endpoint): (
        std::fs::File,
        std::process::Child,
        Option<crate::shell_record::ShellEndpoint>,
    ),
    editor: Option<tilo_process::editor::Socket>,
    on_started: impl FnOnce() -> Option<EndWatch>,
) -> anyhow::Result<()> {
    use std::os::fd::AsFd;
    #[derive(serde::Serialize)]
    struct Leased<'a> {
        #[serde(flatten)]
        response: &'a ServeResponse,
        protocol: u16,
    }
    let mut child = PendingSessionChild(Some(child));
    let close_event = "close-session";
    let ServeResponse::Session {
        session,
        environment,
        ..
    } = response
    else {
        anyhow::bail!("session handoff requires an admitted session");
    };
    let (id, record, audit_dir) = (session.clone(), environment.clone(), store.audit_dir());
    // Terminal gave up on the open before the answer came: nothing holds this
    // session's terminal, so the pending child is stopped (on drop) and the
    // close audited rather than left running unseen.
    let undelivered = |error: anyhow::Error| {
        AuditLog::at(store.audit_dir()).append(
            &crate::audit::AuditEntry::new(&id, &record, close_event, true)
                .because("terminal gone before the session was handed over"),
        );
        error
    };
    let (supervisor_lease, terminal_lease) = UnixStream::pair()?;
    let mut bytes = serde_json::to_vec(&Leased {
        response,
        protocol: SERVICE_PROTOCOL,
    })?;
    bytes.push(b'\n');
    let mut rights = vec![master.as_fd(), terminal_lease.as_fd()];
    if let Some(app) = &editor {
        rights.push(app.as_fd());
    }
    runtime_portal::fd_transport::send_with_fds(writer, &bytes, &rights)
        .map_err(|error| undelivered(error.into()))?;
    drop(editor);
    drop(master);
    drop(terminal_lease);
    let watch = on_started();
    let active = transport.active.clone();
    let child = child.transfer()?;
    active.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    std::thread::spawn(move || {
        let termination = finish_session(&supervisor_lease, child, watch);
        // The shell's programs reach the daemon at its endpoint for as long as it runs.
        drop(endpoint);
        AuditLog::at(audit_dir).append(
            &crate::audit::AuditEntry::new(&id, &record, close_event, true).because(termination),
        );
        active.fetch_sub(1, std::sync::atomic::Ordering::AcqRel);
    });
    Ok(())
}

/// Refuse an open whose environment cannot be built, saying why, logging
/// and auditing it. Returns whether it was refused.
fn refused_unbuildable(
    writer: &mut UnixStream,
    store: &Store,
    environment: Option<&str>,
    record: &str,
) -> anyhow::Result<bool> {
    let Some((refusal, reason)) =
        unbuildable(store, environment, &*crate::images::on_this_device())
    else {
        return Ok(false);
    };
    tracing::warn!(record = %record, %reason, "ush: the environment cannot be built");
    AuditLog::at(store.audit_dir()).append(
        &crate::audit::AuditEntry::new("serve", record, "open-session", false).because(&reason),
    );
    reply(writer, &refusal, None)?;
    Ok(true)
}

/// Why the environment `record` (`None`: the default) cannot be built on
/// this device: the answer for the app and the reason in words. `None` when
/// it resolves. Nothing is written: the session makes the default
/// environment on its first use, so this answer — which Terminal waits for
/// with a short deadline — never includes a durable record write.
pub fn unbuildable(
    store: &Store,
    record: Option<&str>,
    images: &dyn Images,
) -> Option<(ServeResponse, String)> {
    match Records::of(store).resolvable(record, images) {
        Ok(()) => None,
        Err(crate::records::RecordError::NoRuntime(why)) => {
            let reason = format!("no environment can be built on this device: {why}");
            Some((
                ServeResponse::NoRuntime {
                    reason: reason.clone(),
                },
                reason,
            ))
        }
        Err(error) => {
            let reason = error.to_string();
            Some((
                ServeResponse::Denied {
                    reason: reason.clone(),
                },
                reason,
            ))
        }
    }
}

/// Take the person's answer for Terminal's Host target. Only a caller outside every app sandbox —
/// the session, which keeps the answer — may hand it.
fn allow_host(
    caller: &crate::host::Caller,
    expiry: Option<tilo_action_types::Lifetime>,
) -> ServeResponse {
    if *caller != crate::host::Caller::Session {
        return ServeResponse::Denied {
            reason: "only the session hands this answer".into(),
        };
    }
    crate::host::hand_allow(expiry);
    ServeResponse::Allowed
}

fn branch_workspace(caller: &crate::host::Caller, store: &Store, into: &str) -> ServeResponse {
    if *caller != crate::host::Caller::Session {
        return ServeResponse::Denied {
            reason: "only the session branches a workspace".into(),
        };
    }
    let into = match crate::workspace::WorkspaceId::parse(Some(into)) {
        Ok(into) if !into.is_primary() => into,
        Ok(_) => {
            return ServeResponse::Denied {
                reason: "a branch is a workspace of its own".into(),
            };
        }
        Err(reason) => return ServeResponse::Denied { reason },
    };
    let branched = crate::branch::branch_environments(store, &store.for_workspace(&into));
    AuditLog::at(store.audit_dir()).append(
        &crate::audit::AuditEntry::new("serve", "-", "branch-workspace", branched.is_ok())
            .because(format!("{} into {into}", store.workspace_id().as_str())),
    );
    match branched {
        Ok(branched) => ServeResponse::Branched { branched },
        Err(reason) => ServeResponse::Denied { reason },
    }
}

fn directory(
    req: &ServeRequest,
    store: &Store,
) -> Result<(Vec<EnvironmentEntry>, Option<String>), String> {
    let records = Records::of(store);
    let mut created = None;
    match req {
        ServeRequest::CreateEnvironment { name } => {
            let name = name.trim();
            if name.is_empty() {
                return Err("an environment needs a name".into());
            }
            let env = if let Ok(Some(default)) = records.load(tilo_environment::DEFAULT_RECORD) {
                Environment {
                    name: name.to_owned(),
                    runtime: default.runtime,
                    ..Environment::default()
                }
            } else {
                let (release, image) = crate::images::on_this_device().current_runtime()?;
                Environment::new(name, &release, tilo_environment::host_arch(), &image)
            };
            let id: String = uuid::Uuid::new_v4()
                .simple()
                .to_string()
                .chars()
                .take(12)
                .collect();
            let key = format!("env-{id}");
            records.create(&key, &env).map_err(|e| e.to_string())?;
            created = Some(key);
        }
        ServeRequest::EnvironmentAction {
            record,
            action,
            args,
        } => {
            // Only the record's own verbs an app may ask are applied here, read by the record's
            // model itself: what a verb takes, what it refuses and what it writes are the
            // record's declarations, never a second reading of the same verb here.
            if !tilo_action_services::environment_commands::APP_ACTIONS.contains(&action.as_str()) {
                return Err(format!(
                    "`{action}` is not an environment action an app may ask for here"
                ));
            }
            let args = match args {
                serde_json::Value::Object(args) => args.clone(),
                serde_json::Value::Null => serde_json::Map::new(),
                other => {
                    return Err(format!(
                        "`{action}` takes its arguments as an object, not {other}"
                    ));
                }
            };
            let invoked = tilo_resource::__private::build_stamped::<
                tilo_environment::EnvironmentAction,
            >(action, &args, tilo_clock::unix_now_ms_i64())
            .and_then(|invoked| {
                tilo_resource::Invoke::apply(&invoked).map_err(|error| error.to_string())
            })?;
            records.apply(record, invoked).map_err(|e| e.to_string())?;
        }
        ServeRequest::ListEnvironments
        | ServeRequest::OpenSession { .. }
        | ServeRequest::AllowHost { .. }
        | ServeRequest::BranchWorkspace { .. } => {}
    }
    let mut out = Vec::new();
    for key in records.keys().map_err(|e| e.to_string())? {
        if let Ok(Some(env)) = records.load(&key) {
            out.push(EnvironmentEntry::of(&key, &env));
        }
    }
    Ok((out, created))
}

fn serve_host(
    transport: &SessionTransport,
    writer: &mut UnixStream,
    store: &Store,
    (caller, app): (&crate::host::Caller, &str),
    req: &ServeRequest,
) -> anyhow::Result<Served> {
    let ServeRequest::OpenSession {
        cols,
        rows,
        term,
        command,
        requested_by,
        commands,
        ..
    } = req
    else {
        return Ok(Served::Done);
    };
    let ownership = crate::host::SessionOwnership::discover();
    let allowed = crate::host::host_allowed(tilo_clock::unix_now_ms());
    if let Err(denied) = crate::host::decide_host(caller, *requested_by, &ownership, allowed) {
        let reason = denied.reason();
        AuditLog::at(store.audit_dir()).append(
            &crate::audit::AuditEntry::new("serve", "host", "open-session", false).because(&reason),
        );
        let response = if denied == crate::host::HostDenied::NotAllowed {
            ServeResponse::HostNotAllowed { reason }
        } else {
            ServeResponse::Denied { reason }
        };
        reply(writer, &response, None)?;
        return Ok(Served::Refused);
    }
    crate::host::spend_one_time();
    let term = term.as_deref().unwrap_or("xterm-256color");
    let (cols, rows) = (*cols, *rows);
    let Some(account) = crate::host::login_account() else {
        reply(
            writer,
            &ServeResponse::Denied {
                reason: "this account has no passwd entry to take a login shell from".into(),
            },
            None,
        )?;
        return Ok(Served::Done);
    };
    let (master, slave) = open_pty(cols, rows)?;
    let id = uuid::Uuid::new_v4().simple().to_string();
    AuditLog::at(store.audit_dir()).append(&crate::audit::AuditEntry::new(
        &id,
        "host",
        "open-session",
        true,
    ));
    let interactive_bash = command.is_empty() && crate::command_marks::is_bash(&account.shell);
    let key = commands
        .as_deref()
        .filter(|key| interactive_bash && crate::command_marks::valid_key(key));
    let rc = interactive_bash
        .then(|| {
            let rc = store.session_dir(&id).join("shell.bash");
            std::fs::create_dir_all(store.session_dir(&id)).ok()?;
            std::fs::write(&rc, crate::shell_start::bash_rc(key.is_some())).ok()?;
            Some(rc)
        })
        .flatten();
    let commands = key.filter(|_| rc.is_some());
    let Ok(endpoint) = shell_endpoint(writer, store, app, &id)? else {
        return Ok(Served::Refused);
    };
    let mut shell = crate::host::host_command(&account, term, command, rc.as_deref(), commands)?;
    // The shell's own programs ask the daemon itself who its account is, where their workspace
    // calls reach the shell's endpoint as Terminal. Only a Host request `decide_host` admitted
    // reaches here: Terminal's, by the person, on the device they own, with their allow.
    match crate::images::device_actions() {
        Some(daemon) => shell.env(tilo_machine::DAEMON_OWN_VAR, daemon.native()),
        // A shell whose workspace calls reach no daemon of its own keeps none the supervisor
        // inherited: the endpoint it names is the person's daemon, and this shell is no
        // person's own.
        None => shell.env_remove(tilo_machine::DAEMON_OWN_VAR),
    };
    if let Some(endpoint) = &endpoint {
        shell.env(tilo_machine::DAEMON_NATIVE_VAR, endpoint.path());
    }
    let mut child = spawn_on_pty(shell, &slave)?;
    drop(slave);
    if !shell_recorded(writer, store, app, &mut child, &id)? {
        return Ok(Served::Refused);
    }
    hand_off_session(
        transport,
        writer,
        store,
        &ServeResponse::Session {
            session: id,
            environment: "host".into(),
            commands: commands.is_some(),
            editor_protocol: None,
            host_session: None,
        },
        (master, child, endpoint),
        None,
        || None,
    )?;
    Ok(Served::Done)
}

/// The endpoint the shell of session `session` reaches the daemon at, as `app`'s in the store's
/// workspace ([`crate::shell_record::ShellEndpoint`]), made before the shell starts so its
/// programs are named it from their first: none on a computer whose daemon is not reached from
/// here. One that cannot be made refuses the session, saying why (`Err`): its programs would
/// otherwise reach the daemon as the person.
fn shell_endpoint(
    writer: &UnixStream,
    store: &Store,
    app: &str,
    session: &str,
) -> anyhow::Result<Result<Option<crate::shell_record::ShellEndpoint>, Served>> {
    let Some(daemon) = crate::images::device_actions() else {
        return Ok(Ok(None));
    };
    let workspace = store.workspace_id();
    let workspace = if workspace.is_primary() {
        ""
    } else {
        workspace.as_str()
    };
    let made = tilo_machine::account_sockets(rustix::process::getuid().as_raw())
        .map_err(std::io::Error::other)
        .and_then(|sockets| {
            crate::shell_record::ShellEndpoint::serve(
                &sockets.join("shells"),
                session,
                daemon.native().to_path_buf(),
                (app, workspace),
            )
        });
    match made {
        Ok(endpoint) => Ok(Ok(Some(endpoint))),
        Err(error) => {
            let reason = format!("the shell's way to Tilo could not be made: {error}");
            AuditLog::at(store.audit_dir()).append(
                &crate::audit::AuditEntry::new(session, "-", "open-session", false)
                    .because(&reason),
            );
            reply(
                &mut writer.try_clone()?,
                &ServeResponse::Denied { reason },
                None,
            )?;
            Ok(Err(Served::Refused))
        }
    }
}

/// Tell this computer's daemon that `child`, the shell of session `session` just started, is
/// `app`'s in the store's workspace ([`crate::shell_record`]), before the session is handed out:
/// from then on the daemon judges the shell, and every program typed in it, as that app, never as
/// the person whose account it runs as. A record the daemon refuses ends the shell and refuses the
/// session, saying why; `false` then.
fn shell_recorded(
    writer: &UnixStream,
    store: &Store,
    app: &str,
    child: &mut std::process::Child,
    session: &str,
) -> anyhow::Result<bool> {
    match crate::shell_record::record(child.id(), app, store.workspace_id()) {
        Ok(crate::shell_record::Recorded::In(_) | crate::shell_record::Recorded::Unseen) => {
            Ok(true)
        }
        Ok(crate::shell_record::Recorded::NoDaemon) => {
            tracing::debug!("ush: no daemon runs here to judge the shell by its app");
            Ok(true)
        }
        Err(why) => {
            let _ = child.kill();
            let _ = child.wait();
            let reason = format!("the shell could not be started as {app}'s: {why}");
            AuditLog::at(store.audit_dir()).append(
                &crate::audit::AuditEntry::new(session, "-", "open-session", false)
                    .because(&reason),
            );
            reply(
                &mut writer.try_clone()?,
                &ServeResponse::Denied { reason },
                None,
            )?;
            Ok(false)
        }
    }
}

/// Wait for whichever side of a served session ends first and tear the other down; returns
/// the line the audit log records.
///
/// The private lease is the lifetime capability in both directions. When Terminal closes
/// its end, this tears down exactly the child it created: dropping the pty master is not
/// enough, because a PID-namespace init may survive a terminal hangup. When the child exits
/// first it is reaped at once and the connection closed, which is how Terminal tells a
/// finished session from the hand-off window in which its pty master also reports
/// `EIO`.
fn finish_session(
    stream: &UnixStream,
    mut child: std::process::Child,
    watch: Option<EndWatch>,
) -> String {
    match wait_for_guest_or_terminal(stream, &child) {
        LifetimeEnd::GuestExited => {
            let status = child.wait();
            // How it ended — a server bridge's status, a local guest's setup
            // report: a terminal that asked reads it before the lease closes,
            // and tells a shell that exited from a connection that was lost
            // or a guest that never started.
            let mut failed = None;
            if let Some(watch) = watch {
                let end = watch
                    .ended
                    .join()
                    .unwrap_or_else(|_| GuestEnd::SetupFailed("the session's watch failed".into()));
                if watch.report
                    && let Ok(mut line) = serde_json::to_vec(&EndReport::from(&end))
                {
                    line.push(b'\n');
                    let _ = (&*stream).write_all(&line);
                }
                if let GuestEnd::SetupFailed(reason) = end {
                    failed = Some(reason);
                }
            }
            let _ = stream.shutdown(std::net::Shutdown::Both);
            match (status, failed) {
                (_, Some(reason)) => format!("not set up: {reason}"),
                (Ok(status), None) => format!("exit {}", status.code().unwrap_or(-1)),
                (Err(error), None) => format!("wait failed: {error}"),
            }
        }
        LifetimeEnd::TerminalClosed => match child.try_wait() {
            Ok(Some(status)) => format!("exit {}", status.code().unwrap_or(-1)),
            Ok(None) => match child.kill().and_then(|()| child.wait()) {
                Ok(status) => format!("terminal closed; exit {}", status.code().unwrap_or(-1)),
                Err(error) => format!("terminal closed; teardown failed: {error}"),
            },
            Err(error) => format!("status failed: {error}"),
        },
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LifetimeEnd {
    GuestExited,
    TerminalClosed,
}

/// Block until either the guest process exits or Terminal's end of the
/// session connection becomes readable (closed, or an unexpected byte).
///
/// Waits on a pidfd so neither side is polled. Without pidfd support the
/// guest's exit cannot be observed separately, so only the terminal side is
/// waited on, as before.
fn wait_for_guest_or_terminal(stream: &UnixStream, child: &std::process::Child) -> LifetimeEnd {
    let Ok(pid) = libc::pid_t::try_from(child.id()) else {
        return wait_for_terminal(stream);
    };
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let Ok(raw) = std::os::fd::RawFd::try_from(raw) else {
        return wait_for_terminal(stream);
    };
    if raw < 0 {
        return wait_for_terminal(stream);
    }
    let pidfd = unsafe { std::os::fd::OwnedFd::from_raw_fd(raw) };
    let mut fds = [
        libc::pollfd {
            fd: stream.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: pidfd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
    ];
    loop {
        let ready = unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) };
        if ready >= 0 {
            break;
        }
        if std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            return wait_for_terminal(stream);
        }
    }
    let [terminal, guest] = fds;
    if guest.revents != 0 && terminal.revents == 0 {
        LifetimeEnd::GuestExited
    } else {
        LifetimeEnd::TerminalClosed
    }
}

fn wait_for_terminal(stream: &UnixStream) -> LifetimeEnd {
    let mut reader = stream;
    let _ = reader.read(&mut [0u8; 1]);
    LifetimeEnd::TerminalClosed
}

struct Launch<'a> {
    store: &'a Store,
    environment: Option<&'a str>,
    term: &'a str,
    host_root: &'a Path,
    command: &'a [String],
    commands: Option<&'a str>,
    editor: Option<&'a tilo_process::editor::Socket>,
    /// The endpoint the shell's programs reach the daemon at ([`crate::shell_record`]).
    daemon: Option<&'a Path>,
}

fn spawn_attached(
    launch: &Launch<'_>,
    slave: &std::fs::File,
) -> std::io::Result<(std::process::Child, OwnedFd)> {
    let exe = runtime_binary()?;
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("run");
    cmd.arg(crate::setup::TERMINAL_FD_ARG)
        .arg(crate::setup::TERMINAL_FD.to_string());
    if let Some(record) = launch.environment {
        cmd.arg("--environment").arg(record);
    }
    cmd.arg("--host-root").arg(launch.host_root);
    // Held until the spawn: the editor endpoint, moved off the descriptor
    // the terminal takes in the child.
    let moved_editor = match launch.editor {
        Some(editor)
            if [crate::setup::TERMINAL_FD, crate::command_marks::KEY_FD]
                .contains(&editor.as_fd().as_raw_fd()) =>
        {
            Some(editor.as_fd().try_clone_to_owned()?)
        }
        _ => None,
    };
    if let Some(editor) = launch.editor {
        use std::os::unix::process::CommandExt;
        let fd = moved_editor
            .as_ref()
            .map_or_else(|| editor.as_fd().as_raw_fd(), AsRawFd::as_raw_fd);
        cmd.arg("--editor-fd").arg(fd.to_string());
        // SAFETY: only this owned endpoint is inherited by the trusted runtime.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
    }
    // Keep the ticket here. The child is recorded as the app at spawn.
    let setup_line = if let Some(crate::store::Callback::Ticket(ticket)) = &launch.store.callback {
        use std::os::unix::process::CommandExt;
        if ticket.len() != 64 || !ticket.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(std::io::Error::other("invalid shell callback"));
        }
        let read = Records::of(launch.store).serve_setup()?;
        let read = if read.as_raw_fd() == crate::setup::TERMINAL_FD {
            read.try_clone()?
        } else {
            read
        };
        let fd = read.as_raw_fd();
        cmd.arg("--callback-fd").arg(fd.to_string());
        // SAFETY: only this setup endpoint, held until spawn, is inherited by setup.
        unsafe {
            cmd.pre_exec(move || {
                if libc::fcntl(fd, libc::F_SETFD, 0) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        Some(read)
    } else {
        None
    };
    if let Some(key) = launch.commands {
        cmd.arg(crate::command_marks::KEY_ARG);
        crate::command_marks::hand_key(&mut cmd, key)?;
    }
    if !launch.command.is_empty() {
        cmd.arg("--").args(launch.command);
    }
    cmd.env(crate::store::STORE_ENV, launch.store.root());
    cmd.env(crate::store::RECORDS_ENV, launch.store.records_root());
    if let Some(root) = launch.store.grant_root() {
        cmd.env(crate::store::GRANT_ROOT_ENV, root);
    }
    match launch.store.workspace() {
        Some(workspace) => cmd.env(crate::store::WORKSPACE_ENV, workspace),
        None => cmd.env_remove(crate::store::WORKSPACE_ENV),
    };
    match launch.store.files() {
        Some(files) => cmd.env(crate::store::FILES_ENV, files),
        None => cmd.env_remove(crate::store::FILES_ENV),
    };
    cmd.env(
        crate::store::WORKSPACE_ID_ENV,
        launch.store.workspace_id().as_str(),
    );
    cmd.env("TERM", launch.term);
    cmd.env_remove(crate::command_marks::KEY_ENV);
    match launch.daemon {
        Some(daemon) => cmd.env(tilo_machine::DAEMON_NATIVE_VAR, daemon),
        None => cmd.env_remove(tilo_machine::DAEMON_NATIVE_VAR),
    };
    // An environment's guest is the app's, never the person's own shell: its own-computer calls
    // stay its app's even where the supervisor inherited the person's daemon itself.
    cmd.env_remove(tilo_machine::DAEMON_OWN_VAR);
    let (read, write) = diagnostics_pipe()?;
    let child = spawn_on_pty_with(cmd, slave, Some(write))?;
    drop(setup_line);
    drop(moved_editor);
    Ok((child, read))
}

fn spawn_on_pty(
    cmd: std::process::Command,
    slave: &std::fs::File,
) -> std::io::Result<std::process::Child> {
    spawn_on_pty_with(cmd, slave, None)
}

fn diagnostics_pipe() -> std::io::Result<(OwnedFd, OwnedFd)> {
    use std::os::fd::FromRawFd;
    let mut fds = [0; 2];
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: pipe2 succeeded, so both are new descriptors nothing else owns.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

fn spawn_on_pty_with(
    mut cmd: std::process::Command,
    slave: &std::fs::File,
    diagnostics: Option<OwnedFd>,
) -> std::io::Result<std::process::Child> {
    use std::os::unix::process::CommandExt;
    use std::process::Stdio;

    cmd.stdin(Stdio::from(slave.try_clone()?));
    cmd.stdout(Stdio::from(slave.try_clone()?));
    let terminal_too = diagnostics.is_some();
    match diagnostics {
        Some(diagnostics) => cmd.stderr(Stdio::from(diagnostics)),
        None => cmd.stderr(Stdio::from(slave.try_clone()?)),
    };

    // SAFETY: `pre_exec` runs between fork and exec in the child. Every call
    // here is async-signal-safe and none allocates. `setsid` is what makes the
    // child a session leader so `TIOCSCTTY` can hand it the pty; without a
    // controlling terminal the shell has no job control.
    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(std::io::Error::last_os_error());
            }
            // Standard input, not the slave's own number: a descriptor handed at a fixed
            // number ([`crate::command_marks::hand_key`]) may already have replaced that.
            if libc::ioctl(libc::STDIN_FILENO, libc::TIOCSCTTY, 0) < 0 {
                return Err(std::io::Error::last_os_error());
            }
            if terminal_too {
                // Standard input is the pty already; dup2 leaves the copy
                // open across exec.
                if libc::dup2(libc::STDIN_FILENO, crate::setup::TERMINAL_FD) < 0 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    cmd.spawn()
}

/// A pty whose two ends are close-on-exec: neither end travels into the shell, and holding the
/// master is the only thing that keeps the terminal open.
///
/// `openpty` (glibc) leaves both descriptors inheritable, so without this the shell a session
/// starts inherits the *master* as well as its own terminal, and it keeps the terminal's last
/// reader alive itself: when the session ends and the supervisor drops its end, the hangup never
/// arrives and the shell runs on as an orphan, reparented and holding a terminal nothing shows
/// (the Terminal's shell is the one that matters — it is the program a session starts, not one
/// the supervisor could only kill). The fork for `spawn_on_pty` happens between this call and the
/// exec, so the flags reach the child too.
fn open_pty(cols: u16, rows: u16) -> std::io::Result<(std::fs::File, std::fs::File)> {
    use std::os::fd::{AsRawFd as _, FromRawFd};
    let mut master: RawFd = -1;
    let mut slave: RawFd = -1;
    let size = libc::winsize {
        ws_row: rows,
        ws_col: cols,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    let rc = unsafe {
        libc::openpty(
            &raw mut master,
            &raw mut slave,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &raw const size,
        )
    };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: `openpty` succeeded, so both are owned, open descriptors. `fcntl` only reads and rewrites
    // their descriptor flags; both calls are async-signal-safe and neither allocates.
    let pty = unsafe {
        let pty = (
            std::fs::File::from_raw_fd(master),
            std::fs::File::from_raw_fd(slave),
        );
        for end in [&pty.0, &pty.1] {
            let fd = end.as_raw_fd();
            let flags = libc::fcntl(fd, libc::F_GETFD);
            if flags < 0 || libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) < 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        pty
    };
    Ok(pty)
}

fn reply(
    stream: &mut UnixStream,
    response: &ServeResponse,
    fd: Option<BorrowedFd<'_>>,
) -> anyhow::Result<()> {
    let mut bytes = serde_json::to_vec(response)?;
    bytes.push(b'\n');
    match fd {
        None => {
            stream.write_all(&bytes)?;
            stream.flush()?;
        }
        Some(fd) => send_with_fd(&*stream, &bytes, fd)?,
    }
    Ok(())
}

pub use runtime_portal::fd_transport::{recv_with_fd, send_with_fd};

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_environment::{DEFAULT_RECORD, PackageId};
    use tilo_test_env::SpawnUnderEnvLock as _;

    #[test]
    fn shell_callback_follows_the_daemons_workspace_and_returns_a_denial() {
        use serde_json::{Value, json};
        use std::os::unix::net::UnixListener;
        const WORKSPACE: &str = "3f2504e0-4f89-11d3-9a0c-0305e82c3301";
        let dir = tempfile::tempdir().unwrap();
        let store = Store::at(dir.path());
        let documents = UnixListener::bind(store.records_root()).unwrap();
        let socket = dir.path().join("supervisor");
        let listener = UnixListener::bind(&socket).unwrap();
        let supervisor = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            serve_one(&stream, &store, Path::new("/")).unwrap();
        });
        let daemon = std::thread::spawn(move || {
            let (mut stream, _) = documents.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let call: Value = serde_json::from_str(&line).unwrap();
            let args = &call["params"]["arguments"];
            assert_eq!(args["path"], "devices#terminalRecords");
            assert_eq!(args["args"]["workspace"], WORKSPACE);
            assert_eq!(args["args"]["callback"], "ab".repeat(32));
            let refused = json!({"jsonrpc":"2.0","id":1,"result":{
                "content":[{"type":"text","text":""}],
                "structuredContent":{"status":"failed","error":{"code":"shell-runtime","message":"denied by workspace"}}
            }});
            writeln!(stream, "{refused}").unwrap();
        });
        let line = crate::control_line::ControlLine::at(socket).with_callback(|_, _, _| {
            Ok(Some(crate::control_line::ReturnTicket {
                ticket: "ab".repeat(32),
                lease: Box::new(()),
            }))
        });
        let answer = line
            .ask_value(
                WORKSPACE,
                &json!({
                    "op":"list-environments", "workspace":"another", "callback":"forged"
                }),
            )
            .unwrap();
        drop(line);
        supervisor.join().unwrap();
        daemon.join().unwrap();
        assert_eq!(answer["result"], "denied");
        assert!(
            answer["reason"]
                .as_str()
                .unwrap()
                .contains("denied by workspace")
        );
        assert!(!answer.to_string().contains(&"ab".repeat(32)));
    }

    #[test]
    fn a_marked_host_shell_is_a_login_shell_that_tab_completes_and_shows_no_program_its_key() {
        use std::io::{Read as _, Write as _};
        let bash = std::env::var_os("PATH")
            .map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
            .unwrap_or_default()
            .into_iter()
            .map(|dir| dir.join("bash"))
            .find(|path| path.is_file())
            .expect("bash, the shell whose completion is under test");
        let home = tempfile::tempdir().unwrap();
        std::fs::write(
            home.path().join(".bash_profile"),
            "export FROM_PROFILE=login\n. ~/.bashrc\n",
        )
        .unwrap();
        std::fs::write(home.path().join(".bashrc"), "env > ~/bashrc-saw\n").unwrap();
        std::fs::create_dir(home.path().join("fixture-unique-directory")).unwrap();
        let session = tempfile::tempdir().unwrap();
        let rc = session.path().join("shell.bash");
        std::fs::write(&rc, crate::shell_start::bash_rc(true)).unwrap();
        let account = crate::host::LoginAccount {
            user: "you".into(),
            home: home.path().to_path_buf(),
            shell: bash,
        };
        let key = "k3y0fth1ss3ss10n";
        let mut cmd =
            crate::host::host_command(&account, "xterm-256color", &[], Some(&rc), Some(key))
                .unwrap();
        cmd.env("HISTFILE", home.path().join("history"));
        cmd.env("INPUTRC", "/dev/null");
        let (mut master, slave) = open_pty(80, 24).unwrap();
        let mut child = spawn_on_pty(cmd, &slave).unwrap();
        drop(slave);
        let mut reader = master.try_clone().unwrap();
        let (seen_tx, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 4096];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 || seen_tx.send(buffer[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        master
            .write_all(b"echo \"[$FROM_PROFILE]\" fixture-uni\t\n")
            .unwrap();
        let mut output = Vec::new();
        let expected = "[login] fixture-unique-directory/";
        tilo_test_env::wait_for("the completed line's output", || {
            while let Ok(chunk) = seen.try_recv() {
                output.extend(chunk);
            }
            String::from_utf8_lossy(&output)
                .contains(expected)
                .then_some(())
        });
        let prompt = format!("\x1b]133;A;k={key}\x07");
        assert!(
            String::from_utf8_lossy(&output).contains(&prompt),
            "{output:?}"
        );
        // After the rc file read the key, what other programs of the account can see.
        let bashrc = std::fs::read_to_string(home.path().join("bashrc-saw")).unwrap();
        let environ = std::fs::read(format!("/proc/{}/environ", child.id())).unwrap();
        let environ = String::from_utf8_lossy(&environ);
        assert_eq!(
            (bashrc.contains(key), environ.contains(key)),
            (false, false),
            "a program .bashrc starts: {bashrc}\n/proc/<bash>/environ: {environ:?}"
        );
        master.write_all(b"exit\n").unwrap();
        child.wait().unwrap();
    }

    /// An environment's guest is the app's, never the person's own shell: the daemon's own
    /// endpoint the supervisor inherited is not passed on to it, while the rest of its
    /// environment is.
    #[test]
    fn an_environments_guest_inherits_no_daemons_own_endpoint() {
        use std::io::{Read as _, Write as _};
        use std::os::unix::fs::PermissionsExt as _;
        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("guest");
        std::fs::write(
            &script,
            "#!/bin/sh\nprintf 'own=[%s] kept=[%s]\\n' \"$TILO_DAEMON_OWN\" \"$TILO_TEST_CONTROL\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("TILO_USH_BIN", &script)
            .set("TILO_DAEMON_OWN", "/inherited/own.sock")
            .set("TILO_TEST_CONTROL", "kept");
        let store = Store::at(dir.path().join("store"));
        crate::records::testing::keep_serving(store.records_root());
        store.ensure().unwrap();
        let launch = Launch {
            store: &store,
            environment: None,
            term: "xterm-256color",
            host_root: dir.path(),
            command: &[],
            commands: None,
            editor: None,
            daemon: None,
        };
        let (mut master, slave) = open_pty(80, 24).unwrap();
        let (mut child, _diagnostics) = spawn_attached(&launch, &slave).unwrap();
        drop(slave);
        let mut reader = master.try_clone().unwrap();
        let (seen_tx, seen) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buffer = [0_u8; 4096];
            while let Ok(n) = reader.read(&mut buffer) {
                if n == 0 || seen_tx.send(buffer[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let mut output = Vec::new();
        tilo_test_env::wait_for("the guest's environment", || {
            while let Ok(chunk) = seen.try_recv() {
                output.extend(chunk);
            }
            String::from_utf8_lossy(&output)
                .contains("kept=[kept]")
                .then_some(())
        });
        assert!(
            String::from_utf8_lossy(&output).contains("own=[] kept=[kept]"),
            "the guest inherited the daemon's own endpoint: {}",
            String::from_utf8_lossy(&output)
        );
        let _ = master.write_all(b"\n");
        child.wait().unwrap();
    }

    tilo_test_env::scenario! {
        /// A session's end: the guest, the terminal's connection and the lease, whichever goes first.
        fn a_session_ends_and_its_guest_is_reaped_however_it_ends;

        phase guest_exit_and_failed_handoff_reap_the_exact_child;
        {
            let root = tempfile::tempdir().unwrap();
            let store = Store::at(root.path().join("store"));
            crate::records::testing::keep_serving(store.records_root());
            store.ensure().unwrap();
            for fails in [false, true] {
                let (mut client, mut server) = UnixStream::pair().unwrap();
                let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
                let transport = SessionTransport {
                    active: active.clone(),
                };
                let (master, slave) = open_pty(80, 24).unwrap();
                let child = spawn_on_pty(
                    std::process::Command::new(if fails { "cat" } else { "true" }),
                    &slave,
                )
                .unwrap();
                let pid = child.id();
                drop(slave);
                if fails {
                    client.shutdown(std::net::Shutdown::Both).unwrap();
                }
                let handed = hand_off_session(
                    &transport,
                    &server,
                    &store,
                    &ServeResponse::Session {
                        session: "exact".into(),
                        environment: "default".into(),
                        commands: false,
                        editor_protocol: None,
                        host_session: None,
                    },
                    (master, child, None),
                    None,
                    || None,
                );
                if fails {
                    assert!(handed.is_err());
                } else {
                    handed.unwrap();
                    let (_, mut rights) = runtime_portal::fd_transport::recv_with_fds(&client).unwrap();
                    assert_eq!(rights.len(), 2);
                    let mut lease = UnixStream::from(rights.pop().unwrap());
                    lease
                        .set_read_timeout(Some(tilo_test_env::hang_bound()))
                        .unwrap();
                    assert_eq!(
                        lease.read(&mut [0u8; 1]).unwrap(),
                        0,
                        "guest exit must close only its session lease"
                    );
                    client.write_all(b"control").unwrap();
                    let mut bytes = [0u8; 7];
                    server.read_exact(&mut bytes).unwrap();
                    assert_eq!(&bytes, b"control");
                }
                tilo_test_env::wait_until("the session to be reaped", || {
                    active.load(std::sync::atomic::Ordering::Acquire) == 0
                });
                assert!(
                    !Path::new(&format!("/proc/{pid}")).exists(),
                    "the exact child must be reaped"
                );
            }
        }

        phase persistent_session_leases_cancel_and_reap_without_closing_control;
        {
            let root = tempfile::tempdir().unwrap();
            let store = Store::at(root.path().join("store"));
            crate::records::testing::keep_serving(store.records_root());
            store.ensure().unwrap();
            let (client, mut server) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(tilo_test_env::hang_bound()))
                .unwrap();
            let active = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
            let transport = SessionTransport {
                active: active.clone(),
            };
            for index in 0..13 {
                let environment = if index % 2 == 0 { "default" } else { "host" };
                let (master, slave) = open_pty(80, 24).unwrap();
                let child = spawn_on_pty(std::process::Command::new("cat"), &slave).unwrap();
                let pid = child.id();
                drop(slave);
                let id = uuid::Uuid::new_v4().simple().to_string();
                hand_off_session(
                    &transport,
                    &server,
                    &store,
                    &ServeResponse::Session {
                        session: id.clone(),
                        environment: environment.into(),
                        commands: false,
                        editor_protocol: None,
                        host_session: None,
                    },
                    (master, child, None),
                    None,
                    || None,
                )
                .unwrap();
                let (bytes, mut rights) = runtime_portal::fd_transport::recv_with_fds(&client).unwrap();
                let response: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
                assert_eq!(response["session"], id);
                assert_eq!(response["environment"], environment);
                assert_eq!(response["protocol"], SERVICE_PROTOCOL);
                assert_eq!(rights.len(), 2);
                // Terminal holds the lease as a `SessionLifetime`, whose drop
                // shuts the connection down even while a reader's duplicate of
                // it is still open.
                let lease = runtime_portal::pending_connection::SessionLifetime::new(UnixStream::from(
                    rights.pop().unwrap(),
                ));
                let reader_clone = lease.clone_for_reader().unwrap();
                let terminal = std::fs::File::from(rights.pop().unwrap());
                assert_eq!(unsafe { libc::isatty(terminal.as_raw_fd()) }, 1);
                drop(lease);
                tilo_test_env::wait_until("the session to be reaped", || {
                    active.load(std::sync::atomic::Ordering::Acquire) == 0
                });
                assert!(
                    !Path::new(&format!("/proc/{pid}")).exists(),
                    "session child must be reaped"
                );
                drop(reader_clone);
                drop(terminal);
                (&client).write_all(b"live").unwrap();
                let mut bytes = [0u8; 4];
                server.read_exact(&mut bytes).unwrap();
                assert_eq!(
                    &bytes, b"live",
                    "session cancellation must not consume control"
                );
            }
        }

        phase the_session_ends_when_the_guest_or_the_terminal_does;
        {
            {
                let (supervisor_end, _terminal_end) = UnixStream::pair().expect("socket pair");
                let mut child = std::process::Command::new("true")
                    .spawn_locked()
                    .expect("spawn guest");
                assert_eq!(
                    wait_for_guest_or_terminal(&supervisor_end, &child),
                    LifetimeEnd::GuestExited,
                    "an exited guest must end the session while Terminal still holds its end"
                );
                assert!(child.wait().expect("reap guest").success());
            }
            {
                let (supervisor_end, terminal_end) = UnixStream::pair().expect("socket pair");
                let mut child = std::process::Command::new("sleep")
                    .arg("30")
                    .spawn_locked()
                    .expect("spawn guest");
                drop(terminal_end);
                assert_eq!(
                    wait_for_guest_or_terminal(&supervisor_end, &child),
                    LifetimeEnd::TerminalClosed
                );
                assert!(child.try_wait().expect("guest status").is_none());
                child.kill().expect("stop guest");
                let _ = child.wait();
            }
        }

        phase a_sessions_lease_tells_a_terminal_that_asked_how_it_ended;
        // A served session's lease tells a terminal that asked how it ended: a
        // shell that exited, or a guest that was never set up.
        {
            for (end, line, report) in [
                (GuestEnd::Exited, Some(r#"{"ended":"exited"}"#), true),
                (
                    GuestEnd::SetupFailed("no image".into()),
                    Some(r#"{"ended":"failed","reason":"no image"}"#),
                    true,
                ),
                (GuestEnd::Exited, None, false),
            ] {
                let (supervisor, terminal) = UnixStream::pair().expect("socket pair");
                let child = std::process::Command::new("true")
                    .spawn_locked()
                    .expect("spawn the guest");
                let watch = EndWatch {
                    ended: std::thread::spawn(move || end),
                    report,
                };
                let termination = finish_session(&supervisor, child, Some(watch));
                let mut read = String::new();
                (&terminal)
                    .read_to_string(&mut read)
                    .expect("the lease closes after the report");
                if let Some(line) = line {
                    assert!(
                        termination.starts_with("exit") || termination.starts_with("not set up"),
                        "{termination}"
                    );
                    assert_eq!(read.trim_end(), line);
                } else {
                    assert!(termination.starts_with("exit"), "{termination}");
                    assert!(
                        read.is_empty(),
                        "a terminal that did not ask is told nothing"
                    );
                }
            }
        }

        phase cancelling_a_terminal_connection_kills_and_reaps_its_guest_with_clones_open;
        {
            let (supervisor, terminal) = UnixStream::pair().expect("socket pair");
            let _reader_clone = terminal.try_clone().expect("reader lifetime clone");
            let child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("spawn guest");
            let pid = libc::pid_t::try_from(child.id()).expect("guest pid");
            terminal
                .shutdown(std::net::Shutdown::Both)
                .expect("cancel pending or accepted session");
            let termination = finish_session(&supervisor, child, None);
            assert!(
                termination.starts_with("terminal closed; exit"),
                "{termination}"
            );
            // SAFETY: waitpid writes only to this local status; WNOHANG cannot block.
            let mut status = 0;
            assert_eq!(
                unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) },
                -1,
                "production teardown must reap the child, not leave a zombie"
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
        }

        phase failed_descriptor_handoff_kills_and_reaps_the_unclaimed_child;
        {
            let (mut supervisor, terminal) = UnixStream::pair().expect("socket pair");
            terminal
                .shutdown(std::net::Shutdown::Both)
                .expect("cancel before reply");
            let (master, _slave) = open_pty(80, 24).expect("PTY");
            let child = std::process::Command::new("sleep")
                .arg("30")
                .spawn_locked()
                .expect("spawn guest or bridge");
            let pid = libc::pid_t::try_from(child.id()).expect("child pid");
            let handed = reply(
                &mut supervisor,
                &ServeResponse::Session {
                    session: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                    environment: "default".into(),
                    commands: false,
                    editor_protocol: None,
                    host_session: None,
                },
                Some(master.as_fd()),
            );
            assert!(
                handed.is_err(),
                "the cancelled terminal cannot accept a descriptor"
            );
            // The pending guard owns the child until a handoff is accepted.
            drop(PendingSessionChild(Some(child)));
            // SAFETY: waitpid writes only to this local status; WNOHANG cannot block.
            let mut status = 0;
            assert_eq!(
                unsafe { libc::waitpid(pid, &raw mut status, libc::WNOHANG) },
                -1,
                "the production failed-handoff path must reap the child"
            );
            assert_eq!(
                std::io::Error::last_os_error().raw_os_error(),
                Some(libc::ECHILD)
            );
        }
    }

    tilo_test_env::scenario! {
        /// The service socket's requests and replies.
        fn the_service_protocol_names_targets_and_keeps_its_wire_form;

        phase persistent_control_negotiates_before_open_and_preserves_the_authenticated_caller;
        {
            let root = tempfile::tempdir().unwrap();
            let store = Store::at(root.path().join("store"));
            crate::records::testing::keep_serving(store.records_root());
            store.ensure().unwrap();
            let (mut client, server) = UnixStream::pair().unwrap();
            client
                .set_read_timeout(Some(tilo_test_env::hang_bound()))
                .unwrap();
            client
                .set_write_timeout(Some(tilo_test_env::hang_bound()))
                .unwrap();
            let worker = std::thread::spawn(move || serve_one(&server, &store, Path::new("/")));
            client
                .write_all(&crate::host::encode_handoff("so.tilo.unrelated").unwrap())
                .unwrap();
            client
                .write_all(b"{\"op\":\"hello\",\"protocol\":2}\n")
                .unwrap();
            let mut reader = BufReader::new(client.try_clone().unwrap());
            let mut hello = String::new();
            reader.read_line(&mut hello).unwrap();
            let accepted = serde_json::from_str::<serde_json::Value>(&hello).unwrap();
            let mut denied = Vec::new();
            if accepted["result"] == "ready" {
                for index in 0..13 {
                    let requested_by = if index % 2 == 0 { "person" } else { "agent" };
                    let request = serde_json::json!({
                        "op": "open-session", "target": {"kind": "host"},
                        "requested_by": requested_by
                    });
                    writeln!(client, "{request}").unwrap();
                    let mut response = String::new();
                    reader.read_line(&mut response).unwrap();
                    denied.push(serde_json::from_str::<serde_json::Value>(&response).unwrap());
                }
                client.write_all(b"not-json\n").unwrap();
                let mut malformed = String::new();
                reader.read_line(&mut malformed).unwrap();
                let refusal: serde_json::Value = serde_json::from_str(&malformed).unwrap();
                assert_eq!(refusal["result"], "denied");
                assert_eq!(reader.read_line(&mut String::new()).unwrap(), 0);
            }
            drop(reader);
            drop(client);
            worker.join().unwrap().unwrap();
            assert_eq!(accepted["result"], "ready", "{accepted}");
            assert_eq!(accepted["protocol"], 2);
            assert_eq!(denied.len(), 13);
            for refusal in denied {
                assert_eq!(refusal["result"], "denied", "{refusal}");
            }
        }

        phase a_session_reply_keeps_its_wire_form;
        {
            let reply = ServeResponse::Session {
                session: "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".into(),
                environment: "default".into(),
                commands: true,
                editor_protocol: None,
                host_session: None,
            };
            assert_eq!(
                serde_json::to_string(&reply).unwrap(),
                "{\"result\":\"session\",\"session\":\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\",\"environment\":\"default\",\"commands\":true}"
            );
        }

        phase serve_builds_environments_and_refuses_the_host_target;
        {
            assert_eq!(decide_serve(&open(Target::default_environment())), Ok(None));
            assert_eq!(
                decide_serve(&open(Target::Environment {
                    record: Some("work".into()),
                })),
                Ok(Some("work".into()))
            );
            let err = decide_serve(&open(Target::Host)).unwrap_err();
            assert!(err.starts_with("not available"), "{err}");

            let host: ServeRequest = serde_json::from_str(
                r#"{"op":"open-session","target":{"kind":"host"},"requested_by":"agent"}"#,
            )
            .unwrap();
            assert!(matches!(
                host,
                ServeRequest::OpenSession {
                    target: Target::Host,
                    requested_by: crate::host::RequestedBy::Agent,
                    ..
                }
            ));
            assert!(matches!(
                open(Target::Host),
                ServeRequest::OpenSession {
                    requested_by: crate::host::RequestedBy::Person,
                    ..
                }
            ));
            let refused: ServeResponse =
                serde_json::from_str(r#"{"result":"host-not-allowed","reason":"ask"}"#).unwrap();
            assert_eq!(
                refused,
                ServeResponse::HostNotAllowed {
                    reason: "ask".into()
                }
            );
            let err = decide_serve(&open(Target::Environment {
                record: Some("../../etc".into()),
            }))
            .unwrap_err();
            assert!(err.contains("does not name"), "{err}");
        }

        phase a_session_request_names_its_target_and_may_name_a_program;
        {
            let shell: ServeRequest =
                serde_json::from_str(r#"{"op":"open-session","target":{"kind":"environment"}}"#)
                    .unwrap();
            assert!(matches!(
                shell,
                ServeRequest::OpenSession { ref target, ref command, .. }
                    if *target == Target::default_environment() && command.is_empty()
            ));
            let program: ServeRequest = serde_json::from_str(
                r#"{"op":"open-session","target":{"kind":"environment","record":"work"},"command":["htop","-d","5"]}"#,
            )
            .unwrap();
            assert!(matches!(
                program,
                ServeRequest::OpenSession { ref command, .. } if command == &["htop", "-d", "5"]
            ));
            assert_eq!(decide_serve(&program).unwrap(), Some("work".into()));
        }

        phase the_environment_directory_lists_creates_and_renames_records;
        {
            let dir = tempfile::tempdir().unwrap();
            let store = Store::at(dir.path().join("ush"));
            crate::records::testing::keep_serving(store.records_root());
            store.ensure().unwrap();
            let records = Records::at(store.records_root());
            let mut default = Environment::new(
                tilo_environment::DEFAULT_NAME,
                "2026.10",
                tilo_environment::host_arch(),
                &PackageId::from_bytes([1; 32]),
            );
            default.tools.clear();
            records.create(DEFAULT_RECORD, &default).unwrap();

            let (listed, created) = directory(&ServeRequest::ListEnvironments, &store).unwrap();
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0].key, DEFAULT_RECORD);
            assert!(created.is_none());

            let (created, made) = directory(
                &ServeRequest::CreateEnvironment {
                    name: " Writing ".into(),
                },
                &store,
            )
            .unwrap();
            let key = made.expect("the created record is named");
            let writing = created
                .iter()
                .find(|entry| entry.key == key)
                .expect("the new environment is listed");
            assert_eq!(writing.name, "Writing");
            assert!(writing.tools.is_empty() && writing.grants.is_empty());
            assert_eq!(
                records.load(&writing.key).unwrap().unwrap().runtime,
                default.runtime,
                "a new environment starts on the default environment's runtime"
            );

            let (renamed, _) = directory(
                &ServeRequest::EnvironmentAction {
                    record: writing.key.clone(),
                    action: "rename".into(),
                    args: serde_json::json!({"name": "Prose"}),
                },
                &store,
            )
            .unwrap();
            assert!(renamed.iter().any(|entry| entry.name == "Prose"));

            let granted_dir = dir.path().join("src");
            std::fs::create_dir_all(&granted_dir).unwrap();
            let (granted, _) = directory(
                &ServeRequest::EnvironmentAction {
                    record: writing.key.clone(),
                    action: "grant-dir".into(),
                    args: serde_json::json!({"path": granted_dir.display().to_string(), "write": true}),
                },
                &store,
            )
            .unwrap();
            let entry = granted.iter().find(|e| e.key == writing.key).unwrap();
            assert_eq!(
                entry.grants,
                vec![(granted_dir.display().to_string(), true)]
            );
            assert!(
                directory(
                    &ServeRequest::EnvironmentAction {
                        record: writing.key.clone(),
                        action: "grant-dir".into(),
                        args: serde_json::json!({"path": "/usr", "write": true}),
                    },
                    &store,
                )
                .is_err(),
                "the record's own rules still refuse what the guest builds itself"
            );
            assert!(
                directory(
                    &ServeRequest::EnvironmentAction {
                        record: writing.key.clone(),
                        action: "append".into(),
                        args: serde_json::json!({
                            "device": "this-device",
                            "paths": ["/elsewhere/notes"],
                            "text": "one line",
                        }),
                    },
                    &store,
                )
                .is_err(),
                "a path no grant covers is refused, by the record's own verb"
            );
            assert!(
                directory(
                    &ServeRequest::EnvironmentAction {
                        record: writing.key.clone(),
                        action: "set-runtime".into(),
                        args: serde_json::Value::Null,
                    },
                    &store,
                )
                .is_err(),
                "a verb asked without what it takes is refused"
            );
            assert!(
                directory(
                    &ServeRequest::EnvironmentAction {
                        record: writing.key.clone(),
                        action: "make".into(),
                        args: serde_json::json!({"name": "Mine"}),
                    },
                    &store,
                )
                .is_err(),
                "a record is made by the runtime, never asked of an existing one"
            );
            assert!(
                directory(
                    &ServeRequest::CreateEnvironment { name: "  ".into() },
                    &store
                )
                .is_err()
            );
        }
    }

    fn open(target: Target) -> ServeRequest {
        ServeRequest::OpenSession {
            target,
            cols: 80,
            rows: 24,
            term: None,
            command: Vec::new(),
            requested_by: crate::host::RequestedBy::Person,
            commands: None,
            editor_protocol: None,
            end_report: false,
            record: None,
            host_session: None,
        }
    }

    struct FixtureImages(PathBuf);
    impl Images for FixtureImages {
        fn tree(&self, id: &PackageId) -> Result<PathBuf, String> {
            let tree = self.0.join(id.to_hex());
            tree.is_dir()
                .then_some(tree)
                .ok_or_else(|| format!("{id} is not here"))
        }
        fn check_tool(&self, tool: &PackageId, _runtime: &PackageId) -> Result<(), String> {
            if *tool == PackageId::from_bytes([9; 32]) {
                Err("tool was built for another runtime".into())
            } else {
                Ok(())
            }
        }
        fn current_runtime(&self) -> Result<(String, PackageId), String> {
            Ok(("2026.10".into(), PackageId::from_bytes([1; 32])))
        }
    }

    fn session_in(dir: &Path) -> Session {
        let images = dir.join("images");
        for byte in [1_u8, 2] {
            let tree = images.join(PackageId::from_bytes([byte; 32]).to_hex());
            std::fs::create_dir_all(tree.join("usr/bin")).unwrap();
            std::fs::create_dir_all(tree.join("etc")).unwrap();
        }
        std::fs::write(
            images
                .join(PackageId::from_bytes([1; 32]).to_hex())
                .join("usr/bin/bash"),
            b"",
        )
        .unwrap();
        let store = Store::at(dir.join("ush"));
        crate::records::testing::keep_serving(store.records_root());
        store.ensure().unwrap();
        Session::new(
            store,
            SessionOptions::default(),
            Arc::new(FixtureImages(images)),
            Arc::new(tilo_environment::NoToolBuilder),
        )
    }

    #[test]
    fn an_environment_asks_for_its_socket_in_its_records_workspace_and_binds_it() {
        use std::io::{BufRead as _, Write as _};
        const W1: &str = "3f2504e0-4f89-11d3-9a0c-0305e82c3301";
        crate::require_trusted_loader!();
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("agent.sock");
        let listener = tilo_files::native::socket::bind(&socket).unwrap();
        let session_side = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for _ in 0..2 {
                let (stream, _) = listener.accept().unwrap();
                let mut line = Vec::new();
                std::io::BufReader::new(stream.try_clone().unwrap())
                    .read_until(b'\n', &mut line)
                    .unwrap();
                let request =
                    runtime_portal::environment_socket::Request::of(line.trim_ascii_end()).unwrap();
                let reply = runtime_portal::environment_socket::Reply::Opened {
                    path: PathBuf::from(format!(
                        "/run/user/1/tilo-session/environments/{}.sock",
                        asked.len()
                    )),
                    workspace: request.workspace.clone().unwrap_or_else(|| "front".into()),
                };
                (&stream).write_all(&reply.line()).unwrap();
                asked.push(request);
            }
            asked
        });

        let files = dir.path().join("files");
        std::fs::create_dir_all(&files).unwrap();
        let w1 = crate::workspace::WorkspaceId::parse(Some(W1)).unwrap();
        let mut session = session_in(dir.path());
        session.store = session
            .store
            .clone()
            .with_workspace(&files)
            .for_workspace(&w1);
        let resolved = session.resolve().unwrap();
        let lease = crate::mcp_server::open_at(
            &socket,
            &session.store,
            &session.environment_id(&resolved.key),
            &resolved.environment,
        )
        .expect("the session opened a socket");
        assert_eq!(lease.workspace(), W1);

        let primary = session_in(&dir.path().join("primary"));
        let primary_resolved = primary.resolve().unwrap();
        let front = crate::mcp_server::open_at(
            &socket,
            &primary.store,
            &primary.environment_id(&primary_resolved.key),
            &primary_resolved.environment,
        )
        .expect("the session opened a socket");
        assert_eq!(front.workspace(), "front", "the session chose");

        let asked = session_side.join().unwrap();
        assert_eq!(asked[0].environment, format!("{W1}/default"));
        assert_eq!(asked[0].workspace.as_deref(), Some(W1));
        assert_eq!(asked[1].environment, "personal/default");
        assert_eq!(asked[1].workspace, None);

        session.opts.mcp_server = Some(lease.path().to_path_buf());
        let plan = session
            .plan(
                &resolved,
                PathBuf::from("/tmp/b.sock"),
                PathBuf::from("/tmp/f.bpf"),
            )
            .unwrap();
        let argv: Vec<String> = crate::guest::build_argv(&plan, None)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        assert!(
            argv.windows(3).any(|w| w
                == [
                    "--bind-try",
                    "/run/user/1/tilo-session/environments/0.sock",
                    tilo_paths::login::GUEST_AGENT_SOCKET
                ]),
            "{argv:?}"
        );
        assert!(
            argv.windows(3).any(|w| w
                == [
                    "--setenv",
                    tilo_paths::login::AGENT_SOCKET_ENV,
                    tilo_paths::login::GUEST_AGENT_SOCKET
                ]),
            "{argv:?}"
        );
    }

    #[test]
    fn a_workspace_session_is_planned_with_its_own_files_and_says_where_it_runs() {
        const W1: &str = "3f2504e0-4f89-11d3-9a0c-0305e82c3301";
        crate::require_trusted_loader!();
        let dir = tempfile::tempdir().unwrap();
        let mut session = session_in(dir.path());
        let files = dir.path().join("files");
        std::fs::create_dir_all(files.join(".workspaces/other")).unwrap();
        let w1 = crate::workspace::WorkspaceId::parse(Some(W1)).unwrap();
        session.store = session
            .store
            .clone()
            .with_workspace(&files)
            .for_workspace(&w1);
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("SHELL", "/bin/bash");

        let resolved = session.resolve().unwrap();
        assert_eq!(resolved.environment.workspace, W1);
        let tree = files.join(".workspaces").join(W1);
        assert_eq!(Path::new(&resolved.environment.home_dir), tree);
        let plan = session
            .plan(
                &resolved,
                PathBuf::from("/tmp/b.sock"),
                PathBuf::from("/tmp/f.bpf"),
            )
            .unwrap();
        assert!(plan.home_by_grants);
        assert_eq!(plan.home, tree);
        assert_eq!(plan.trusted_dirs, std::slice::from_ref(&tree));
        assert!(
            plan.trusted_dirs
                .iter()
                .chain(&plan.readable_dirs)
                .all(|dir| dir.starts_with(&plan.home) || !dir.starts_with(&files)),
            "nothing else of the files: {plan:?}"
        );
        assert_eq!(
            plan.var_dir,
            dir.path()
                .join("ush/workspaces")
                .join(W1)
                .join("environments/default/var")
        );
        let argv: Vec<String> = crate::guest::build_argv(&plan, None)
            .iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        let set = |name: &str| {
            argv.windows(3)
                .find(|w| w[0] == "--setenv" && w[1] == name)
                .map(|w| w[2].clone())
        };
        assert_eq!(set(crate::workspace::WORKSPACE_ENV).as_deref(), Some(W1));
        assert_eq!(
            set(crate::workspace::ENVIRONMENT_ENV),
            Some(format!("{W1}/default"))
        );
        let id = crate::workspace::EnvironmentId::parse(&format!("{W1}/default")).unwrap();
        assert_eq!(
            crate::workspace::environment_workspace(&session.store, &id).unwrap(),
            w1,
            "the record says the same"
        );

        // The primary workspace's session says so too.
        let primary = session_in(&dir.path().join("primary"));
        let resolved = primary.resolve().unwrap();
        let plan = primary
            .plan(
                &resolved,
                PathBuf::from("/tmp/b.sock"),
                PathBuf::from("/tmp/f.bpf"),
            )
            .unwrap();
        assert!(plan.env.contains(&(
            crate::workspace::WORKSPACE_ENV.to_owned(),
            "personal".to_owned()
        )));
        assert!(plan.env.contains(&(
            crate::workspace::ENVIRONMENT_ENV.to_owned(),
            "personal/default".to_owned()
        )));
    }

    #[test]
    fn the_plan_comes_from_the_record_its_images_and_its_grants() {
        crate::require_trusted_loader!();
        let dir = tempfile::tempdir().unwrap();
        let session = session_in(dir.path());
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("SHELL", "/bin/bash");

        let resolved = session.resolve().unwrap();
        assert_eq!(resolved.key, DEFAULT_RECORD);
        assert_eq!(resolved.images.len(), 1);
        assert!(resolved.images[0].0.starts_with("runtime "));

        let records = session.records();
        let granted = dir.path().join("src");
        std::fs::create_dir_all(&granted).unwrap();
        records
            .apply(
                DEFAULT_RECORD,
                Environment::ADD_TOOL.with((
                    vec!["pandoc".into()],
                    tilo_environment::host_arch().to_owned(),
                    PackageId::from_bytes([2; 32]).to_string(),
                )),
            )
            .unwrap();
        records
            .apply(
                DEFAULT_RECORD,
                Environment::GRANT_DIR.with((granted.display().to_string(), true)),
            )
            .unwrap();

        let resolved = session.resolve().unwrap();
        assert!(
            resolved.images[0].0.contains("pandoc"),
            "the tool stacks on top"
        );
        assert!(resolved.images[1].0.starts_with("runtime "));
        let plan = session
            .plan(
                &resolved,
                PathBuf::from("/tmp/b.sock"),
                PathBuf::from("/tmp/f.bpf"),
            )
            .unwrap();
        assert_eq!(plan.trusted_dirs, vec![granted]);
        assert!(plan.readable_dirs.is_empty());
        assert_eq!(
            plan.guest_home,
            session.store.environment_home(DEFAULT_RECORD)
        );
        assert_eq!(plan.var_dir, session.store.environment_var(DEFAULT_RECORD));
        assert_eq!(plan.shell, crate::shell_host::guest_shell_path());
        assert_eq!(plan.environment, tilo_environment::DEFAULT_NAME);
        assert!(
            plan.masked
                .contains(&session.store.root().canonicalize().unwrap())
        );
    }

    fn add_tool(session: &Session, package: &str, arch: &str, byte: u8) {
        session
            .records()
            .apply(
                DEFAULT_RECORD,
                Environment::ADD_TOOL.with((
                    vec![package.into()],
                    arch.into(),
                    PackageId::from_bytes([byte; 32]).to_string(),
                )),
            )
            .unwrap();
    }

    struct BuildsTwo;
    impl ToolBuilder for BuildsTwo {
        fn build(
            &self,
            runtime: &PackageId,
            _packages: &[String],
            _progress: &mut dyn Write,
        ) -> Result<PackageId, tilo_environment::ToolBuildError> {
            if *runtime == PackageId::from_bytes([1; 32]) {
                Ok(PackageId::from_bytes([2; 32]))
            } else {
                Err(tilo_environment::ToolBuildError::Failed(
                    "wrong runtime".into(),
                ))
            }
        }
    }

    tilo_test_env::scenario! {
        /// What a session is given before its guest starts.
        fn a_session_is_set_up_with_its_tools_home_and_pty;

        phase a_tool_without_an_image_here_is_built_here_and_recorded;
        {
            let dir = tempfile::tempdir().unwrap();
            let mut session = session_in(dir.path());
            session.builder = Arc::new(BuildsTwo);
            session.resolve().unwrap();
            let other = if tilo_environment::host_arch() == "x86_64" {
                "aarch64"
            } else {
                "x86_64"
            };
            add_tool(&session, "pandoc", other, 5);

            let resolved = session.resolve().unwrap();
            assert!(
                resolved.images[0].0.contains("pandoc"),
                "{:?}",
                resolved.images
            );
            let tool = &resolved.environment.tools[0];
            assert_eq!(
                tool.image(tilo_environment::host_arch()).unwrap(),
                Some(PackageId::from_bytes([2; 32])),
                "the image built here is recorded next to the other architecture's"
            );
            assert_eq!(
                tool.image(other).unwrap(),
                Some(PackageId::from_bytes([5; 32]))
            );
        }

        phase a_tool_that_cannot_be_used_or_built_stops_the_session_with_the_reason;
        {
            let dir = tempfile::tempdir().unwrap();
            let session = session_in(dir.path());
            session.resolve().unwrap();
            let arch = tilo_environment::host_arch();
            add_tool(&session, "gone", arch, 7);
            let err = session.resolve().unwrap_err().to_string();
            assert!(
                err.contains("is not here") && err.contains("not available"),
                "{err}"
            );

            session
                .records()
                .apply(
                    DEFAULT_RECORD,
                    Environment::REMOVE_TOOL.with(vec!["gone".into()]),
                )
                .unwrap();
            add_tool(&session, "elsewhere", arch, 9);
            let err = session.resolve().unwrap_err().to_string();
            assert!(err.contains("another runtime"), "{err}");

            let mut named = session_in(dir.path());
            named.opts.environment = Some("work".into());
            let err = named.resolve().unwrap_err().to_string();
            assert!(err.contains("no environment"), "{err}");
        }

        phase the_guest_home_is_seeded_once;
        {
            let dir = tempfile::tempdir().unwrap();
            let home = dir.path().join("home");
            seed_guest_home(&home).unwrap();
            let rc = home.join(".bashrc");
            assert!(rc.is_file());
            std::fs::write(&rc, b"# edited by the user\n").unwrap();
            seed_guest_home(&home).unwrap();
            assert_eq!(
                std::fs::read_to_string(&rc).unwrap(),
                "# edited by the user\n"
            );
        }

        phase a_pty_opens_at_the_requested_size_and_survives_the_socket;
        {
            {
                let (master, _slave) = open_pty(120, 40).unwrap();
                let mut size: libc::winsize = unsafe { std::mem::zeroed() };
                let rc = unsafe { libc::ioctl(master.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
                assert_eq!(rc, 0);
                assert_eq!((size.ws_col, size.ws_row), (120, 40));
            }
            {
                let (a, b) = UnixStream::pair().unwrap();
                let (master, mut slave) = open_pty(80, 24).unwrap();

                send_with_fd(&a, b"{\"result\":\"session\"}\n", &master).unwrap();
                let (payload, fd) = recv_with_fd(&b).unwrap();
                assert!(String::from_utf8_lossy(&payload).contains("session"));
                let fd = fd.expect("no descriptor arrived");

                // Write on the slave, read it back through the received master. If the
                // descriptor were not the same terminal this would block or fail.
                slave.write_all(b"hello\n").unwrap();
                slave.flush().unwrap();
                let mut buf = [0u8; 32];
                let n = std::fs::File::from(fd).read(&mut buf).unwrap();
                assert!(n > 0, "nothing came back through the received descriptor");
                assert!(String::from_utf8_lossy(&buf[..n]).contains("hello"));
            }
        }
    }
}
