//! A device's one daemon, started in this test's process, and the people, keys and devices that
//! reach it the ways production reaches it.
//!
//! [`run`] starts the daemon (`tilo-runtime`'s [`Daemon`]) exactly as a computer starts it: the
//! person is founded in an identity store of the test's own, and the daemon serves their
//! workspace, answers its device's dispatch on its endpoint (`tilo-actions/1`), takes its
//! keys' sessions and runs its workspaces' agents and triggers. Everything a test does goes
//! through the paths a person, an SDK, an agent or another device uses:
//!
//! | In a test | What reaches the daemon |
//! |---|---|
//! | [`Host::workspace`] | the workspace founded on the daemon, its own workspace |
//! | [`Host::key`], then [`Key::get`] / [`Key::post`] | `/v1`, as the SDKs call it in process |
//! | [`Key::tool`] | the per-workspace MCP endpoint a key's agent calls |
//! | [`Host::agent`], then [`Agent::tool`] | `tilo mcp`: an agent run the device hands its person's MCP client |
//! | [`Host::member`], then [`Member::call`] | another device of the person, over `tilo-actions/1` |
//! | [`Host::visitor`] | a key the workspace has no certificate for ([`Caller::visitor`]) |
//! | [`stranger`], then [`endpoint`] | another person's computer, dialling through the relay |
//! | [`Host::restart`] | the computer restarting its daemon on the same home |
//! | [`Host::dispatch`] | the daemon's one dispatch, as the person's own call |
//!
//! Each test runs in a process of its own, with a home, identity store and profile of its own:
//! the daemon is the device, and a device is one per process. [`run`] starts that process
//! itself; under nextest, which runs each test in a process anyway, it costs one more start.
//!
//! # Porting a test
//!
//! A test that started a `tilo-server` with an agent supervisor and reached it through a
//! harness becomes one [`run`]:
//!
//! ```ignore
//! #[test]
//! fn a_key_lists_what_the_workspace_publishes() {
//!     host::run(|host| async move {
//!         let key = host.key("Visa backend");
//!         let (status, listed) = key
//!             .get(&format!("/v1/workspaces/{}/resources", host.workspace()))
//!             .await;
//!         assert_eq!(status, 200, "{listed}");
//!     });
//! }
//! ```
//!
//! - `start(&root, &device, state)` and `Hosted` go: [`run`] is the host, and its person is
//!   [`Host::person`].
//! - A page or a browser device is [`Host::member`]; one the workspace does not know is
//!   [`Host::visitor`].
//! - `approved_key` and a token on `api.dispatch` become [`Host::key`] and [`Key::get`] /
//!   [`Key::post`]; an `Mcp` session on `/mcp` becomes [`Key::tool`].
//! - `WorkspaceActions::new(..).attach(..)` and `invoked(..)` become [`Host::dispatch`] and
//!   [`call`].
//! - The test is a plain `#[test]`: the body is async, and runs on a runtime [`run`] makes.

pub use test_server::apps;

mod second;

#[allow(
    unused_imports,
    reason = "re-exported for split test binaries that use Second"
)]
pub use second::{Second, invitation_for};

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ed25519_dalek::SigningKey;
use serde_json::{Value, json};
use tilo_actions::remote::answered;
use tilo_actions::remote::{
    APPLICATION_RESOURCE_PREFIX, APPLICATION_START_ACTION, ActionCallError, ActionProvider, Caller,
    CataloguePage, CatalogueQuery, InvokeArgument, InvokeRequest, MAX_CATALOGUE_PAGE, ReadAnswer,
    ReceiptStatus, RemoteActionTarget, ResourceAddress, ResourceCopy, ResourceReadRequest,
    ResourceReads as _, WORKSPACE_GOVERNANCE_PROVIDER, application_action_target,
    workspace_provider,
};
use tilo_actions::{ActionAddress, ActionOutput, InvocationId, InvocationUpdate};
use tilo_app_host::agents::{EngineActions, WorkspaceActionProvider, agent_keys};
use tilo_peer_state::actions::{ActionService, NoActions, RemoteDevice};
use tilo_person_services::model_answers::scripted::{Reply, ScriptedProvider};
use tilo_person_services::model_answers::{ModelDescriptor, ProviderProfile, ProviderProtocol};
use tilo_person_services::this_computer::Linking;
use tilo_runtime::RuntimeServices as _;
use tilo_runtime::device::services::Daemon;
use tilo_server_protocol::WorkspaceId;
use tilo_test_env::SpawnUnderEnvLock as _;
use tilo_user_identity::{AgentScope, DeviceCapabilities, DeviceCert, StatementSigner as _};

/// Names the test the process [`run`] starts runs, and where its profile is.
const OWN: &str = "TILO_HOST_TEST";
const PROFILE: &str = "TILO_HOST_TEST_PROFILE";
/// How long a call over the device link is followed before a test fails on it.
const FOLLOW: Duration = Duration::from_secs(30);

/// Run `body` against a daemon of its own, in a process of its own: the test that calls it
/// passes when `body` returns.
///
/// # Panics
///
/// When the daemon does not start, or `body` fails.
pub fn run<F, Fut>(body: F)
where
    F: FnOnce(Arc<Host>) -> Fut,
    Fut: Future<Output = ()>,
{
    run_with(&[], body);
}

/// Run `body` in a process of its own, with a home, identity and profile of its own and its
/// person founded, but no daemon started: `body` starts the device's daemon itself, at the
/// profile it is handed.
///
/// # Panics
///
/// When the person cannot be founded, or `body` fails.
pub fn in_own_process(body: impl FnOnce(&Path)) {
    in_own_process_with(&[], body);
}

/// [`in_own_process`], on a device that has the tilolang apps `apps` (directories under
/// `apps/tl`) installed ([`run_with`]).
///
/// # Panics
///
/// As [`in_own_process`], and when an app does not build or install.
pub fn in_own_process_with(apps: &[&str], body: impl FnOnce(&Path)) {
    let test = std::thread::current()
        .name()
        .expect("libtest names a test's thread after the test")
        .to_owned();
    if std::env::var(OWN).ok().as_deref() != Some(test.as_str()) {
        own_process(&test, apps, &[]);
        return;
    }
    say_what_went_wrong();
    let profile = PathBuf::from(std::env::var_os(PROFILE).expect("the profile is named"));
    // The person is founded as the daemon founds them: with the device key made at first boot
    // and taken, then let go of for the daemon `body` starts.
    let keys = tilo_identity::provisioning::collaboration_identity_paths();
    tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
    tilo_runtime::device::services::found_account_person(
        &keys,
        "",
        tilo_runtime::device::services::this_account_uid(),
    )
    .unwrap();
    drop(taken);
    body(&profile);
}

/// [`in_own_process`] on a device no person has claimed: no workspace is ever admitted on it.
///
/// # Panics
///
/// When `body` fails.
pub fn in_own_unclaimed_process(body: impl FnOnce(&Path)) {
    let test = std::thread::current()
        .name()
        .expect("libtest names a test's thread after the test")
        .to_owned();
    if std::env::var(OWN).ok().as_deref() != Some(test.as_str()) {
        own_process(&test, &[], &[]);
        return;
    }
    say_what_went_wrong();
    body(&PathBuf::from(
        std::env::var_os(PROFILE).expect("the profile is named"),
    ));
}

/// [`run`], on a device that has the tilolang apps `apps` (directories under `apps/tl`)
/// installed, with the runtimes they run on ([`apps::install`]).
///
/// # Panics
///
/// As [`run`], and when an app does not build or install.
pub fn run_with<F, Fut>(apps: &[&str], body: F)
where
    F: FnOnce(Arc<Host>) -> Fut,
    Fut: Future<Output = ()>,
{
    run_with_packages(apps, &[], body);
}

/// [`run_with`], on a device that also has the Rust apps `rust` installed, each named by its
/// package of this tree's `apps/` and the entrypoint binary this run built for it
/// (`("discord", "discord")`): the daemon starts them the way a person's computer does.
///
/// # Panics
///
/// As [`run_with`], and when a package does not install.
pub fn run_with_packages<F, Fut>(apps: &[&str], rust: &[(&str, &str)], body: F)
where
    F: FnOnce(Arc<Host>) -> Fut,
    Fut: Future<Output = ()>,
{
    run_daemon(apps, rust, false, body);
}

/// [`run_with`], with the daemon deciding every change against the surfaces of the apps
/// installed here, as the daemon's program does from its first line
/// ([`tilo_runtime::cli::decide_against_installed_surfaces`]): a change whose app surface
/// does not declare what it writes is held back or refused here as on a computer.
///
/// # Panics
///
/// As [`run_with`].
pub fn run_deciding<F, Fut>(apps: &[&str], body: F)
where
    F: FnOnce(Arc<Host>) -> Fut,
    Fut: Future<Output = ()>,
{
    run_daemon(apps, &[], true, body);
}

fn run_daemon<F, Fut>(apps: &[&str], rust: &[(&str, &str)], deciding: bool, body: F)
where
    F: FnOnce(Arc<Host>) -> Fut,
    Fut: Future<Output = ()>,
{
    let test = std::thread::current()
        .name()
        .expect("libtest names a test's thread after the test")
        .to_owned();
    if std::env::var(OWN).ok().as_deref() != Some(test.as_str()) {
        own_process(&test, apps, rust);
        return;
    }
    say_what_went_wrong();
    let profile = PathBuf::from(std::env::var_os(PROFILE).expect("the profile is named"));
    // What the daemon's program mounts, the language runtime among them, as a computer mounts it:
    // the built-in apps' records and the account the device serves are here as they are on a
    // computer running the program.
    if deciding {
        tilo_runtime::cli::decide_against_installed_surfaces();
    }
    tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
    let host = Arc::new(Host::start(&profile));
    // Terminal's shells run in the login's shell runtime, which a computer's user manager starts
    // on its socket in the runtime directory once the computer is a device of its person's: for
    // a test that installs Terminal, started here once the daemon founded the device.
    #[cfg(target_os = "linux")]
    let shell_runtime = apps.contains(&"terminal").then(|| shell_runtime(&profile));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(4)
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(body(Arc::clone(&host)));
    // The test's endpoints and tasks go before the daemon, which is dropped on this thread,
    // outside any runtime, as a computer stops it.
    drop(runtime);
    drop(host);
    #[cfg(target_os = "linux")]
    if let Some(mut shell_runtime) = shell_runtime {
        let _ = shell_runtime.kill();
        let _ = shell_runtime.wait();
    }
}

/// Write the daemon's errors, and every line the apps it starts write to their standard streams,
/// to this process's error output, which the test's own log keeps: an app that ends at its start
/// says why there, as it does in a device's log. `RUST_LOG` adds to it.
pub fn say_what_went_wrong() {
    use tracing_subscriber::layer::SubscriberExt as _;
    use tracing_subscriber::{Layer as _, util::SubscriberInitExt as _};
    let directives =
        tilo_startup_metrics::log_directives(std::env::var("RUST_LOG").ok().as_deref());
    let (traced, also) = tracing_subscriber::reload::Layer::new(None::<AlsoTraced>);
    let said = tracing_subscriber::fmt::layer()
        .with_writer(std::io::stderr)
        .with_filter(tracing_subscriber::EnvFilter::new(directives));
    if tracing_subscriber::registry()
        .with(traced)
        .with(said)
        .try_init()
        .is_ok()
    {
        let _ = ALSO.set(also);
    }
}

/// A layer a test hands this process's events to, beside the log [`say_what_went_wrong`] writes.
pub type AlsoTraced =
    Box<dyn tracing_subscriber::Layer<tracing_subscriber::Registry> + Send + Sync + 'static>;

/// Where [`also_trace`] puts its layer.
static ALSO: std::sync::OnceLock<
    tracing_subscriber::reload::Handle<Option<AlsoTraced>, tracing_subscriber::Registry>,
> = std::sync::OnceLock::new();

/// Hand every event of this process to `layer` from now on, beside the log the harness writes: a
/// test that counts what was traced reads it there.
///
/// `layer` carries no filter of its own: a filtered layer cannot be swapped in after the
/// subscriber started. It sees every event and picks out the ones it counts.
///
/// # Panics
///
/// When the harness keeps no log in this process, or a test already handed it a layer.
pub fn also_trace(layer: AlsoTraced) {
    let also = ALSO
        .get()
        .expect("the harness traces this process: it runs on a daemon of its own");
    also.modify(|traced| {
        assert!(
            traced.is_none(),
            "one layer at a time is traced beside the log"
        );
        *traced = Some(layer);
    })
    .expect("the harness's trace takes the layer");
}

/// Run `test` again, alone, in a process whose home, identity and profile are a new
/// directory's: what [`run`] does everywhere but in that process.
fn own_process(test: &str, apps: &[&str], rust: &[(&str, &str)]) {
    sibling(test, apps, rust, None);
}

/// Run the same fixture as a second independent device. The socket lets the two test
/// processes coordinate joining the workspace without sharing a runtime or identity.
pub(crate) fn sibling(test: &str, apps: &[&str], rust: &[(&str, &str)], peer: Option<&Path>) {
    use std::os::unix::fs::{DirBuilderExt as _, PermissionsExt as _};
    // A short path: the launcher names its service sockets below this one, and a Unix socket's
    // path has a small bound. The test environment's own temporary directory is deep enough to
    // pass it, so this is made at the filesystem's root's temporary directory instead.
    let short = std::path::Path::new("/tmp");
    let base = if short.is_dir() {
        short.to_path_buf()
    } else {
        std::env::temp_dir()
    };
    let root = tempfile::Builder::new()
        .prefix("tilo-h-")
        .tempdir_in(base)
        .unwrap();
    std::fs::set_permissions(root.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let place = |name: &str| {
        let dir = root.path().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    };
    let (config, data) = (place("c"), place("d"));
    // The login's runtime directory, where the daemon binds the sockets this account's own
    // processes reach (the account sign-ins among them): the test's own, never the login's.
    let runtime = place("r");
    std::fs::set_permissions(&runtime, std::fs::Permissions::from_mode(0o700)).unwrap();
    // The account's socket directory is this test's own and private, made before anything
    // else writes there: the display publishes its GPU health beside the daemon's sockets, and
    // the daemon refuses a directory that is not private.
    let sockets = runtime.join("tilo");
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&sockets)
        .unwrap();
    std::fs::set_permissions(&sockets, std::fs::Permissions::from_mode(0o700)).unwrap();
    // The apps the daemon starts draw on a display: a headless compositor for this test's
    // runtime directory, publishing its name in the login as a nested session's compositor
    // does, so the daemon reads it through the path a session's daemon reads.
    #[cfg(target_os = "linux")]
    headless_display(&runtime);
    // The daemon's own profile is private to its person, as a login's is: a shell session it
    // starts is refused a profile anyone else could read.
    let profile = place("p");
    std::fs::set_permissions(&profile, std::fs::Permissions::from_mode(0o700)).unwrap();
    // The profile names no registry, as a test host's configuration does: the workspaces the
    // daemon founds here start from what the test installs, and none reaches the real catalogue.
    std::fs::write(profile.join("registries.toml"), "").unwrap();
    // The device relays through this machine's loopback relay: nothing reaches a relay or a
    // directory out on the internet.
    let (relay, relay_url) = test_server::loopback_relay();
    let installed = if apps.is_empty() && rust.is_empty() {
        Vec::new()
    } else {
        let installed = apps::install(&place("a"), &data, apps);
        for (package, bin) in rust {
            apps::install_rust(&place("a"), package, bin);
        }
        installed
    };
    let output = std::process::Command::new(std::env::current_exe().unwrap())
        .envs(installed)
        // The test is named exactly: run it even where `#[ignore]` keeps it out of an
        // ordinary run, as the check that names it runs it here.
        .args([
            "--exact",
            test,
            "--include-ignored",
            "--nocapture",
            "--test-threads",
            "1",
        ])
        .env_remove("TILO_TEST_PEER")
        .envs(peer.map(|path| ("TILO_TEST_PEER", path)))
        .env(OWN, test)
        .env(PROFILE, profile)
        .env("HOME", place("h"))
        .env("XDG_CONFIG_HOME", &config)
        .env("XDG_DATA_HOME", &data)
        .env("XDG_CACHE_HOME", place("k"))
        .env("XDG_STATE_HOME", place("s"))
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("TILO_IDENTITY_ROOT", place("i"))
        .env(tilo_identity::provisioning::FILE_SECRETS_ENV, "1")
        .env(relay, relay_url)
        .env_remove(runtime_bundle::RUNTIME_DIR_ENV)
        .env_remove("TILO_SVC_COLLAB_FD")
        .env_remove("TILO_SVC_IDENTITY_FD")
        // A daemon here is a person's computer, not a machine configured as a server.
        .env_remove("TILO_SERVER_CONFIG")
        .output_locked()
        .unwrap();
    // Both streams, as the test's own daemon said them: a failure here is the whole reason.
    let out = String::from_utf8_lossy(&output.stdout);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success() && out.contains("1 passed"),
        "{test} on its own daemon: {}\n{out}\n{said}",
        output.status
    );
}

/// The login's shell runtime, started as the user manager's `tilo-ush.service` starts it, in
/// this test's own environment: serving at the socket in its runtime directory that the daemon's
/// one connection to it reaches, and reaching the daemon serving `profile` as every program
/// started beside a daemon named apart reaches it. Answered once it listens.
#[cfg(target_os = "linux")]
fn shell_runtime(profile: &std::path::Path) -> std::process::Child {
    let bin = tilo_test_env::sibling_binary("ush", "tilo-ush");
    let socket = launcher::services::socket_for(launcher::services::USH_SERVICE);
    std::fs::create_dir_all(socket.parent().expect("the services directory")).unwrap();
    let child = std::process::Command::new(&bin)
        .args(["serve", "--socket"])
        .arg(&socket)
        .args(["--host-root", "/"])
        .env("TILO_USH_BIN", &bin)
        .env(tilo_machine::DAEMON_PROFILE_VAR, profile)
        .spawn_locked()
        .expect("the shell runtime starts");
    let deadline = tilo_test_env::hang_deadline();
    while !socket.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the shell runtime never listens at {}",
            socket.display()
        );
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    child
}

/// The account's user manager, with the account's own bus beneath it, as a login session starts
/// the two: a micro-VM boots no init, so a test whose units must be placed in a service of the
/// manager raises it itself. The manager bounds each service in the cgroup a login gives it, and
/// keeps the log at `$XDG_RUNTIME_DIR/manager.log`. Stopped, and its bus with it, when dropped.
pub struct UserManager {
    system_bus: std::process::Child,
    manager: std::process::Child,
}

impl Drop for UserManager {
    fn drop(&mut self) {
        let _ = std::process::Command::new("/usr/bin/systemctl")
            .args(["--user", "exit"])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status_locked();
        for child in [&mut self.manager, &mut self.system_bus] {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// `program` with `args`, bounded: a manager or a bus that takes a message and never answers one
/// would otherwise leave the test waiting with no deadline of its own.
fn bounded(secs: &str, program: &str, args: &[&str]) -> std::io::Result<std::process::Output> {
    std::process::Command::new("/usr/bin/timeout")
        .args(["--signal=KILL", secs, program])
        .args(args)
        .output_locked()
}

/// Raise the account's user manager, answered once it starts a bounded unit of its own.
///
/// # Panics
///
/// When the guest has no root, or the manager, its bus or a unit of it does not start.
pub fn user_manager() -> UserManager {
    use std::process::{Command, Stdio};
    let runtime = std::env::var("XDG_RUNTIME_DIR").expect("the test names its runtime directory");
    let home = std::env::var("HOME").expect("the test names its home");
    std::fs::create_dir_all("/run/systemd/system").expect("a session's system directory");
    // The manager starts the account's own bus as a login's does, on the account's own daemon:
    // the bus service it starts by default wants the journal socket this micro-VM has none of.
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|dir| !dir.is_empty())
        .map_or_else(|| Path::new(&home).join(".config"), PathBuf::from);
    let units = config.join("systemd/user");
    std::fs::create_dir_all(&units).expect("the account's user units");
    let account_bus_log = Path::new(&runtime).join("account-bus.log");
    let drop_in = units.join("dbus-broker.service.d");
    std::fs::create_dir_all(&drop_in).expect("the bus service's own directory");
    std::fs::write(
        drop_in.join("override.conf"),
        format!(
            "[Service]\nExecStart=\n\
             ExecStart=/usr/bin/dbus-daemon --session --address=systemd: --nofork --nopidfile \
             --systemd-activation\n\
             StandardOutput=file:{}\nStandardError=file:{}\n",
            account_bus_log.display(),
            account_bus_log.display()
        ),
    )
    .expect("the account's bus is named");
    // The manager bounds each service in the cgroup a login gives it: root's own slice, with
    // the controllers delegated to the manager's unit.
    let unit = Path::new("/sys/fs/cgroup/user.slice/user-0.slice/user@0.service");
    for dir in [
        PathBuf::from("/sys/fs/cgroup"),
        PathBuf::from("/sys/fs/cgroup/user.slice"),
        PathBuf::from("/sys/fs/cgroup/user.slice/user-0.slice"),
        unit.to_path_buf(),
    ] {
        std::fs::create_dir_all(&dir).unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
        std::fs::write(dir.join("cgroup.subtree_control"), "+cpu +memory +pids")
            .unwrap_or_else(|error| panic!("{}: {error}", dir.display()));
    }
    let scope = unit.join("init.scope");
    std::fs::create_dir_all(&scope).expect("the manager's own scope");
    std::fs::write(scope.join("cgroup.procs"), std::process::id().to_string())
        .expect("this process joins the manager's scope");
    // A booted computer has a system bus under its manager, and the manager connects to it;
    // this micro-VM has none, so one is raised here.
    std::fs::create_dir_all("/run/dbus").expect("a system bus's directory");
    let system_log = Path::new(&runtime).join("system-bus.log");
    let system_bus = Command::new("/usr/bin/dbus-daemon")
        .args(["--system", "--nofork"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&system_log).expect("the system bus's log"))
        .spawn_locked()
        .expect("the system bus starts");
    tilo_test_env::wait_for("the system bus to listen", || {
        Path::new("/run/dbus/system_bus_socket")
            .exists()
            .then_some(())
    });
    let manager_log = Path::new(&runtime).join("manager.log");
    let manager = Command::new("/usr/lib/systemd/systemd")
        .args(["--user", "--log-target=console"])
        .env("XDG_RUNTIME_DIR", &runtime)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&manager_log).expect("the manager's log"))
        .spawn_locked()
        .expect("the account's user manager starts");
    let mut manager = UserManager {
        system_bus,
        manager,
    };
    tilo_test_env::wait_for(
        format!(
            "the account's user manager to answer (what it says is in {})",
            manager_log.display()
        ),
        || {
            let state =
                bounded("5", "/usr/bin/systemctl", &["--user", "is-system-running"]).ok()?;
            (state.status.success() || String::from_utf8_lossy(&state.stdout).trim() == "degraded")
                .then_some(state)
        },
    );
    // A manager that answers and then stops says so in its status: a check would be placed in
    // nothing, so what it said is part of failing here. Wait on its own ending, bounded, so a
    // manager that stops is caught as it does rather than after a pause: passing says only that
    // the bound came first.
    let bound = Duration::from_secs(3);
    let checked = Instant::now();
    let stopped = loop {
        if let Some(ended) = manager.manager.try_wait().expect("the manager's status") {
            break Some(ended);
        }
        if checked.elapsed() >= bound {
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(
        stopped.is_none(),
        "the account's user manager stopped as it started: {stopped:?}: {}",
        std::fs::read_to_string(&manager_log).unwrap_or_default()
    );
    // A manager starts a transient unit of its own before any check's: one that cannot says so
    // here, with what it and its bus said, rather than as a check that observed nothing to bound.
    let probe = bounded(
        "20",
        "/usr/bin/systemd-run",
        &[
            "--user",
            "--quiet",
            "--wait",
            "--pipe",
            "--unit",
            "tilo-check-probe",
            "/bin/true",
        ],
    );
    assert!(
        probe.as_ref().is_ok_and(|probe| probe.status.success()),
        "the account's manager starts no unit: {probe:?}\nits log:\n{}\nits bus:\n{}",
        std::fs::read_to_string(&manager_log).unwrap_or_default(),
        std::fs::read_to_string(&account_bus_log).unwrap_or_default()
    );
    manager
}

/// A headless compositor for the test's runtime directory `runtime`, listening on a
/// `wayland-N` socket there and publishing its name in the login the daemon reads
/// ([`tilo_paths::login::WAYLAND_DISPLAY_FILE`]), as a nested session's compositor publishes
/// its own. It runs until this test process ends.
#[cfg(target_os = "linux")]
fn headless_display(runtime: &Path) {
    let (ready, listening) = std::sync::mpsc::channel();
    let runtime = runtime.to_path_buf();
    std::thread::Builder::new()
        .name("tilo-display".to_owned())
        .spawn(move || {
            let mut compositor = {
                // The compositor names its socket, and publishes it, in the runtime directory
                // it is told: the environment is held for that alone, and let go before the
                // test's own daemon starts, which takes the environment lock to spawn it.
                let mut environment = tilo_test_env::ScopedEnv::new();
                environment.set("XDG_RUNTIME_DIR", &runtime);
                environment.remove("WAYLAND_DISPLAY");
                let mut compositor =
                    tilo_compositor::Compositor::headless(Box::new(tilo_compositor::StackPolicy))
                        .expect("a headless compositor");
                compositor
                    .add_output(&tilo_compositor::OutputConfig::new("HEADLESS-1", 1280, 800))
                    .expect("the headless output");
                compositor.listen().expect("the display listens");
                compositor
            };
            ready.send(()).expect("the test waits for its display");
            compositor.run(|_| false).expect("the compositor runs");
        })
        .expect("the display's thread");
    listening.recv().expect("the display listens");
}

/// The daemon a test runs against, and its person.
pub struct Host {
    /// The daemon running now: [`Host::restart`] stops it and starts the next on the same home.
    daemon: Mutex<Option<Arc<Daemon>>>,
    profile: PathBuf,
    workspace: String,
    person: String,
    /// The person's root, kept here as the computer that founded them keeps it: what certifies
    /// their keys and devices.
    root: tilo_identity::store::SigningIdentity,
    /// The person's browser, certified the first time a page is opened in it.
    browser: std::sync::OnceLock<(SigningKey, DeviceCert)>,
}

impl Host {
    fn start(profile: &Path) -> Self {
        // Founding signs as the device, which only the process that took its key does: this one
        // takes the computer's key for the founding, made here when the computer has none yet,
        // and lets go of it for the daemon it starts next.
        let keys = tilo_identity::provisioning::collaboration_identity_paths();
        tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
        let taken = tilo_device_identity::persist::take_device_key(&keys).unwrap();
        tilo_runtime::device::services::found_account_person(
            &keys,
            "",
            tilo_runtime::device::services::this_account_uid(),
        )
        .unwrap();
        drop(taken);
        let daemon = Arc::new(Daemon::start_reporting(profile, &mut |_| {}).unwrap());
        // The origin connectors the apps here start reach this daemon's one dispatch, as the
        // daemon serving a person's part hands it to them.
        daemon.hand_actions_to_connectors();
        // As the computer's daemon does once its person's part runs: each app's own process is
        // handed its line, which carries the shells it opens.
        daemon.hand_apps_their_lines();
        let root = tilo_identity::store::load_from_path(
            tilo_runtime::device::services::device_root_record().expect("the person founded here"),
        )
        .unwrap();
        Self {
            // The person's workspace is founded as the daemon starts, in the step that made
            // their root here.
            workspace: daemon
                .workspace()
                .expect("the person's workspace, founded with their root"),
            person: daemon.actor().to_owned(),
            daemon: Mutex::new(Some(daemon)),
            profile: profile.to_owned(),
            root,
            browser: std::sync::OnceLock::new(),
        }
    }

    /// The daemon running now.
    #[must_use]
    pub fn daemon(&self) -> Arc<Daemon> {
        Arc::clone(
            self.daemon
                .lock()
                .unwrap()
                .as_ref()
                .expect("a daemon runs between restarts"),
        )
    }

    /// Record `app`'s install in the person's workspace, as installing it there records one: the
    /// workspace runs the version this computer has, and the app keeps its own records in it.
    /// A computer that installed an app in its own store alone is a workspace that never knew
    /// the app, whose records it then refuses.
    ///
    /// # Panics
    ///
    /// When the workspace refuses the install.
    pub async fn install_app(&self, app: &str) {
        self.install_app_into(self.workspace(), app).await;
    }

    /// [`Self::install_app`] in `workspace`, one this device is a member of.
    ///
    /// # Panics
    ///
    /// When the workspace refuses the install.
    pub async fn install_app_into(&self, workspace: &str, app: &str) {
        let daemon = self.daemon();
        tilo_workspace_service::workspaces::fixtures::install_app(
            daemon.workspaces(),
            workspace,
            app,
        )
        .await
        .unwrap_or_else(|error| panic!("{app} is installed in {workspace}: {error}"));
    }

    /// Stop the daemon and start it again on the same home, as the computer does when it
    /// restarts: what it kept is read back. Keys and devices made before reach the stopped
    /// one, so the test drops them first and makes new ones.
    ///
    /// # Panics
    ///
    /// When something still holds the stopped daemon, or the next one does not start.
    pub async fn restart(&self) {
        let stopped = self.daemon.lock().unwrap().take().expect("a daemon runs");
        let stopped = Arc::try_unwrap(stopped)
            .unwrap_or_else(|_| panic!("a key or agent of the test still holds the daemon"));
        let profile = self.profile.clone();
        // A computer stops its daemon and starts the next outside any runtime of its own.
        let started = tokio::task::spawn_blocking(move || {
            drop(stopped);
            Daemon::start_reporting(&profile, &mut |_| {}).unwrap()
        })
        .await
        .unwrap();
        assert_eq!(
            started.workspace().expect("the workspace"),
            self.workspace,
            "the same workspace"
        );
        let started = Arc::new(started);
        started.hand_apps_their_lines();
        *self.daemon.lock().unwrap() = Some(started);
    }

    /// Link a model on this computer and answer the workspace's calls through `replies`, one
    /// per call: the model its agents answer a turn on. The profile is the computer's own
    /// choice, as the Agent models pane links one, and the provider is what the workspace asks
    /// for the replies, as a person's provider answers.
    ///
    /// # Panics
    ///
    /// When the computer's model choice cannot be linked.
    pub fn scripted_models(
        &self,
        replies: impl IntoIterator<Item = Reply>,
    ) -> Arc<ScriptedProvider> {
        let daemon = self.daemon();
        let workspaces = daemon.workspaces();
        let profile = ProviderProfile {
            id: "scripted".to_owned(),
            label: "Scripted".to_owned(),
            protocol: ProviderProtocol::OpenAiCompatible,
            endpoint: "http://127.0.0.1:9/v1".to_owned(),
            models: vec![ModelDescriptor {
                tool_calling: true,
                ..ModelDescriptor::new("scripted")
            }],
            default_model: Some("scripted".to_owned()),
            ..ProviderProfile::local_vllm()
        };
        let mut config =
            tilo_person_services::PersonServices::of(workspaces).workspace_models(self.workspace());
        config.default_profile = Some(profile.id.clone());
        config.profiles = vec![profile];
        assert!(
            tilo_person_services::PersonServices::of(workspaces)
                .link_this_computer(self.workspace(), &config, Linking::Chosen)
                .expect("the computer's model choice is linked"),
            "the workspace runs on the model this computer chose"
        );
        let scripted = ScriptedProvider::answering(replies);
        tilo_person_services::PersonServices::of(workspaces).answer_models_with(scripted.clone());
        scripted
    }

    /// The workspace the daemon founded for its person.
    #[must_use]
    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    /// The person, by their id: the hex of their root.
    #[must_use]
    pub fn person(&self) -> &str {
        &self.person
    }

    /// The daemon's one dispatch in its founded workspace, as the person's own call: what the
    /// desktop, `tilo do` and the person's apps reach.
    #[must_use]
    pub fn dispatch(&self) -> Arc<dyn ActionProvider + Send + Sync> {
        Arc::new(self.daemon().action_provider().unwrap())
    }

    /// The person, as [`Self::dispatch`] admits them.
    #[must_use]
    pub fn caller(&self) -> Caller {
        Caller::local_person(self.person()).in_workspace(self.workspace())
    }

    /// The person's browser as a page's link verified it, opening pages in `workspace`: the
    /// caller the link takes it as, and the certificate it proved.
    #[must_use]
    pub fn browser_in(&self, workspace: &str) -> (Caller, DeviceCert) {
        let cert = self.browser_key().1;
        let caller =
            tilo_workspace_service::service::local_caller(&cert).in_workspace(workspace.to_owned());
        (caller, cert)
    }

    /// The person's browser's key and certificate: what signs each act on a page, as its page
    /// script does.
    pub fn browser_key(&self) -> (SigningKey, DeviceCert) {
        let made = || self.certify("Ada's browser", DeviceCapabilities::member());
        self.browser.get_or_init(made).clone()
    }

    /// The call the browser holding `key` and `cert` signs for `act` (`{id, target, action}`)
    /// on the page of `app` in the person's workspace, as its page script does (`signedAct`).
    #[must_use]
    pub fn signs(
        &self,
        (key, cert): &(SigningKey, DeviceCert),
        app: &str,
        act: &Value,
    ) -> tilo_actions::remote::SignedCall {
        let mut asked = call(app, ActionAddress::new(app, "act"), act);
        let now = tilo_clock::unix_now_ns();
        let signed = tilo_server_protocol::invocation::sign_invocation_now(
            self.workspace(),
            &asked,
            cert,
            key,
            now,
        );
        asked.signed = Some(Box::new(signed.expect("the browser signs its act")));
        tilo_actions::remote::SignedCall::of(&asked).expect("a signed call")
    }

    /// The person's root revokes their device `key`, announced from this device as every device
    /// announces a revocation.
    pub async fn revoke(&self, key: [u8; 32]) {
        let mut entry = tilo_user_identity::RevocationEntry {
            user_public_key: self.root.public_key(),
            revoked_device_public_key: key,
            revoked_at_ns: tilo_clock::unix_now_ns(),
            reason: tilo_user_identity::RevocationReason::Compromised,
            signature: [0; 64],
        };
        tilo_user_identity::sign_revocation_entry(&mut entry, &self.root).unwrap();
        self.daemon()
            .workspaces()
            .announce_revocations(vec![entry])
            .await
            .unwrap();
    }

    /// [`Self::browser_in`] the person's workspace.
    #[must_use]
    pub fn browser(&self) -> (Caller, DeviceCert) {
        self.browser_in(self.workspace())
    }

    /// A new key of the person's, `label`, certified by their root with `capabilities`.
    #[must_use]
    pub fn certify(
        &self,
        label: &str,
        capabilities: DeviceCapabilities,
    ) -> (SigningKey, DeviceCert) {
        certified(&self.root, self.root.public_key(), label, capabilities)
    }

    /// A key reaching all the workspaces of whoever `root` is, named `label`, calling this
    /// daemon's `/v1` and MCP as [`Self::key`] does.
    #[must_use]
    pub fn key_of(&self, root: &SigningKey, label: &str) -> Key {
        let (key, cert) = certified(
            root,
            root.verifying_key().to_bytes(),
            label,
            DeviceCapabilities::own_key_grant(AgentScope::AllWorkspaces),
        );
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, label).unwrap();
        Key { direct }
    }

    /// A server key of the person's reaching all their workspaces, named `label`: the key an
    /// SDK or a backend keeps, calling `/v1` and MCP as they do.
    #[must_use]
    pub fn key(&self, label: &str) -> Key {
        let (key, cert) = self.certify(
            label,
            DeviceCapabilities::own_key_grant(AgentScope::AllWorkspaces),
        );
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, label).unwrap();
        Key { direct }
    }

    /// The key `token` carries, as `account/keys#create` answers one: what a program given it
    /// calls this daemon's `/v1` and MCP with.
    ///
    /// # Panics
    ///
    /// `token` carries no key.
    #[must_use]
    pub fn key_carried(&self, token: &str) -> Key {
        let (name, key) = tilo_api::store::carried_key(token).expect("the token carries a key");
        let direct = tilo_api::direct::Direct::here(
            self.daemon().api_here(),
            SigningKey::from_bytes(&key.secret()),
            key.cert().clone(),
            &name,
        )
        .unwrap();
        Key { direct }
    }

    /// A server key of the person's reaching `workspace` alone, named `label`: what a backend
    /// keyed for one customer's workspace is.
    ///
    /// # Panics
    ///
    /// `workspace` is not a workspace id.
    #[must_use]
    pub fn key_reaching(&self, workspace: &str, label: &str) -> Key {
        let id: [u8; 16] = uuid::Uuid::parse_str(workspace)
            .expect("the workspace is named by its id")
            .into_bytes();
        let (key, cert) = self.certify(
            label,
            DeviceCapabilities::own_key_grant(AgentScope::Workspace(id)),
        );
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, label).unwrap();
        Key { direct }
    }

    /// An agent's grant of the person's, named `label`, reaching all their workspaces: a key
    /// their root certified for an agent, which acts as that agent and never as them.
    #[must_use]
    pub fn agent_key(&self, label: &str) -> Key {
        let (key, cert) = self.certify(
            label,
            DeviceCapabilities::agent_grant(AgentScope::AllWorkspaces),
        );
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, label).unwrap();
        Key { direct }
    }

    /// `key`, certified by `cert`, calling this daemon's API as a program holding it does: what a
    /// test that also dials the device link with the same key calls `/v1` and MCP with.
    #[must_use]
    pub fn key_held(&self, key: SigningKey, cert: DeviceCert) -> Key {
        let label = cert.device_label.clone();
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, &label).unwrap();
        Key { direct }
    }

    /// One of the person's own devices, named `label`, as a key: what a page open on their
    /// workspace calls this daemon with, entered in the workspace as their device rather than
    /// as an agent of theirs.
    #[must_use]
    pub fn page_key(&self, label: &str) -> Key {
        let (key, cert) = self.certify(label, DeviceCapabilities::member());
        let direct =
            tilo_api::direct::Direct::here(self.daemon().api_here(), key, cert, label).unwrap();
        Key { direct }
    }

    /// An agent the person runs on this device (`tilo mcp`): the MCP session the daemon hands
    /// its client, in the founded workspace.
    #[must_use]
    pub fn agent(&self) -> Agent {
        self.agent_in(self.workspace())
    }

    /// [`Self::agent`] in `workspace`, a workspace the person's identity reaches: what their
    /// `tilo mcp` asks for it with, so the agent's calls act there.
    #[must_use]
    pub fn agent_in(&self, workspace: &str) -> Agent {
        let session =
            self.daemon().mcp_session_factory(workspace).unwrap()(tilo_mcp::Asked::default())
                .unwrap();
        Agent {
            session,
            calls: std::sync::atomic::AtomicU64::new(1),
            opened: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// The MCP session the workspace service hands a turn of `agent`, named `name`, in the
    /// founded workspace: the per-turn provider over the dispatch a turn makes its calls
    /// through, its agent's own key, and the caller an agent acts as on a turn answering the
    /// person's message. The agent's calls are the agent's, decided by what the workspace grants
    /// it.
    ///
    /// # Panics
    ///
    /// This device certifies no agent's key, the session cannot be bound to a turn, or the
    /// device's action broker is not up.
    #[must_use]
    pub fn turn_agent(&self, agent: &str, name: &str) -> Agent<WorkspaceActionProvider> {
        let daemon = self.daemon();
        let workspace = self.workspace().to_owned();
        let id = WorkspaceId::parse(&workspace).expect("the founded workspace is named by its id");
        let person: [u8; 32] = hex::decode(self.person())
            .expect("the person is named by their root")
            .try_into()
            .expect("a root is 32 bytes");
        let keys = agent_keys::this_device().expect("this device certifies its agents' keys");
        let key = keys
            .grant(id, agent, name, person)
            .expect("this device makes the agent's key");
        // The caller a turn's agent acts as, as the engine builds it: bound to its roster entry,
        // and marked as a turn this device runs here, so every admission reads it as one.
        let caller = Caller::delegated_agent(agent, person, key)
            .in_workspace(workspace)
            .named(name)
            .on_roster(0, person)
            .in_engine_turn_here()
            .in_agent_session("agent-session:test")
            .on_roster_turn(tilo_action_policy::turn::Turn::new(
                "chat/conversation",
                "asked",
            ));
        let dispatch = daemon
            .turn_action_provider()
            .expect("the device's action broker answers its turns");
        let actions = EngineActions::new(dispatch, keys);
        let provider = WorkspaceActionProvider::new(actions, id);
        Agent {
            session: tilo_mcp::McpServer::for_turn(provider, caller)
                .expect("a turn of a delegated agent"),
            calls: std::sync::atomic::AtomicU64::new(1),
            opened: std::sync::atomic::AtomicBool::new(false),
        }
    }

    /// Another device of the person's, `label`, entered in `workspace` and asking the daemon over
    /// the device link (`tilo-actions/1`), as their laptop or phone does.
    pub async fn member(&self, label: &str, workspace: &str) -> Member {
        let (key, cert) = self.certify(label, DeviceCapabilities::member());
        self.daemon()
            .workspaces()
            .enter(workspace, (&cert, &key))
            .await
            .unwrap();
        self.dial(key, Some(cert), workspace).await
    }

    /// A device of another person than this computer's, `label`, in `workspace` as an editor:
    /// the workspace's owner adds the person, and their device lists itself. Who a workspace
    /// shared with other people has among its members. Answered with their person's root, by
    /// which the owner names them.
    pub async fn other_person(&self, label: &str, workspace: &str) -> (Member, [u8; 32]) {
        let (member, cert, _) = self
            .other_member(label, workspace, tilo_workspace_join::Role::Editor)
            .await;
        (member, cert.user_public_key)
    }

    /// A device of another person than this computer's, `label`, whom the workspace's owner
    /// added to `workspace` as `role`, asking the daemon over the device link: the device, its
    /// certificate, and the person's root, which certifies their other keys.
    pub async fn other_member(
        &self,
        label: &str,
        workspace: &str,
        role: tilo_workspace_join::Role,
    ) -> (Member, DeviceCert, SigningKey) {
        let (key, cert, root) = self.other_person_as(label, workspace, role).await;
        (
            self.dial(key, Some(cert.clone()), workspace).await,
            cert,
            root,
        )
    }

    /// A device of another person than this computer's, `label`, whom the workspace's owner added
    /// to `workspace` as `role`, the device listed there: its key and certificate.
    async fn other_person_as(
        &self,
        label: &str,
        workspace: &str,
        role: tilo_workspace_join::Role,
    ) -> (SigningKey, DeviceCert, SigningKey) {
        use tilo_workspace_service::workspaces::{AddMemberRequest, MemberPlace};

        let (root, user) = tilo_user_identity::UserIdentity::generate(label, 1);
        let mut secret = [0; 32];
        getrandom::fill(&mut secret).unwrap();
        let key = SigningKey::from_bytes(&secret);
        let now = tilo_clock::unix_now_ns().saturating_sub(60 * 1_000_000_000);
        let mut cert = DeviceCert {
            user_public_key: user.public_key,
            device_public_key: key.verifying_key().to_bytes(),
            device_label: label.into(),
            capabilities: DeviceCapabilities::member(),
            issued_at_ns: now,
            expires_at_ns: Some(now.saturating_add(24 * 60 * 60 * 1_000_000_000)),
            signature: [0; 64],
            issuer: None,
        };
        tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
        let daemon = self.daemon();
        let workspaces = daemon.workspaces();
        // The owner's add-member action through the workspace's governance: a person is a
        // member before any device of theirs may enter.
        workspaces
            .add_member(
                workspace,
                workspaces.device_cert(),
                AddMemberRequest {
                    request_id: *blake3::hash(&user.public_key).as_bytes(),
                    user_public_key: user.public_key,
                    place: MemberPlace::Role(role),
                    name: Some(label.to_owned()),
                },
            )
            .await
            .expect("the workspace's owner adds the person");
        workspaces
            .enter(workspace, (&cert, &key))
            .await
            .expect("their device lists itself");
        (key, cert, root)
    }

    /// The workspace's owner removes the person `user` from `workspace`, and every device of
    /// theirs with them.
    pub async fn remove_person(&self, workspace: &str, user: [u8; 32]) {
        let daemon = self.daemon();
        let workspaces = daemon.workspaces();
        workspaces
            .change(
                workspace,
                (
                    workspaces.device_cert(),
                    *blake3::hash(&[&user[..], b"removed"].concat()).as_bytes(),
                ),
                tilo_action_policy::Change::RemoveMember {
                    person: hex::encode(user),
                },
            )
            .await
            .expect("the workspace's owner removes the person");
    }

    /// A key no certificate of `workspace` names, asking the daemon over the device link: a
    /// page at the workspace's public entry. It reaches only what the workspace opens to any key.
    pub async fn visitor(&self, workspace: &str) -> Member {
        self.dial(random_key(), None, workspace).await
    }

    /// A device of this person's, `label`, that serves `provider` beside the device's dispatcher:
    /// what another device of theirs answers with on the action link. It holds `workspace` as a
    /// member device does, as its state stands once the device entered it, so it decides what
    /// the daemon asks it back by the workspace's own roster.
    pub async fn member_serving(
        &self,
        label: &str,
        workspace: &str,
        provider: Arc<dyn ActionProvider + Send + Sync>,
    ) -> Member {
        let (key, cert) = self.certify(label, DeviceCapabilities::member());
        let daemon = self.daemon();
        let workspaces = daemon.workspaces();
        workspaces.enter(workspace, (&cert, &key)).await.unwrap();
        let held = workspaces
            .state(workspace)
            .await
            .expect("the daemon holds the workspace the device entered");
        let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .unwrap();
        let service = ActionService::new(key.clone(), Arc::new(NoActions));
        let held = tilo_peer_state::direct::Replica::new(held);
        service.hold(held);
        service.add_provider(provider);
        service.answer_under(cert.clone());
        let remote = Arc::new(service.remote(&endpoint, &self.daemon().endpoint_addr(), workspace));
        let own = Caller::own_person(hex::encode(cert.user_public_key)).in_workspace(workspace);
        Member {
            remote,
            service,
            endpoint,
            own,
            cert: Some(cert),
            signer: key,
        }
    }

    /// `key`, with `cert` where its device answers under one, asking the daemon over the device
    /// link for `workspace`.
    pub async fn dial(
        &self,
        key: SigningKey,
        cert: Option<tilo_user_identity::DeviceCert>,
        workspace: &str,
    ) -> Member {
        let endpoint = iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
            .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
            .relay_mode(iroh::RelayMode::Disabled)
            .bind_addr((std::net::Ipv4Addr::LOCALHOST, 0))
            .unwrap()
            .bind()
            .await
            .unwrap();
        let service = ActionService::new(key.clone(), Arc::new(NoActions));
        // This device answers under its certificate and signs its person's own governance calls
        // with it, as a daemon does once it holds one: an unsigned governance change over the
        // link is refused `SignatureRequired`.
        let own = match &cert {
            Some(cert) => {
                service.answer_under(cert.clone());
                Caller::own_person(hex::encode(cert.user_public_key)).in_workspace(workspace)
            }
            None => Caller::visitor(key.verifying_key().to_bytes()).in_workspace(workspace),
        };
        let remote = Arc::new(service.remote(&endpoint, &self.daemon().endpoint_addr(), workspace));
        Member {
            remote,
            service,
            endpoint,
            own,
            cert,
            signer: key,
        }
    }
}

/// A key of the person's, calling the daemon's API in process.
pub struct Key {
    direct: tilo_api::direct::Direct,
}

impl Key {
    /// `GET path`: the status and the JSON answered.
    pub async fn get(&self, path: &str) -> (u16, Value) {
        self.request("GET", path, &[], b"").await
    }

    /// `POST path` with `body`: the status and the JSON answered.
    pub async fn post(&self, path: &str, body: &Value) -> (u16, Value) {
        self.request("POST", path, &[], body.to_string().as_bytes())
            .await
    }

    /// `GET path`: the status and the bytes answered whole.
    pub async fn bytes(&self, path: &str) -> (u16, Vec<u8>) {
        let answer = self.direct.request("GET", path, &[], b"").await;
        let status = answer.status().as_u16();
        (status, whole(answer).await)
    }

    /// `method path` as a stream of server-sent events, a chunk at a time.
    pub async fn stream(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> Chunks {
        let mut all = vec![("accept".to_owned(), "text/event-stream".to_owned())];
        all.extend(
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned())),
        );
        let answer = self.direct.request(method, path, &all, body).await;
        let streams = answer
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .is_some_and(|value| value.starts_with("text/event-stream"));
        if !streams {
            let status = answer.status();
            panic!(
                "{status} is not a stream: {}",
                String::from_utf8_lossy(&whole(answer).await)
            );
        }
        Chunks(tokio::sync::Mutex::new(Some(answer.into_body())))
    }

    /// `method path` with `headers` and `body`: the status and the JSON answered.
    pub async fn request(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &[u8],
    ) -> (u16, Value) {
        let headers: Vec<(String, String)> = if headers.is_empty() {
            vec![("content-type".into(), "application/json".into())]
        } else {
            headers
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect()
        };
        json_of(self.direct.request(method, path, &headers, body).await).await
    }

    /// The MCP tool `name` with `arguments` (naming the `workspace` it acts in), as the key's
    /// agent calls it: its `tools/call` result.
    pub async fn tool(&self, name: &str, arguments: &Value) -> Value {
        self.tool_calling(name, arguments, Value::Null).await
    }

    /// [`Self::tool`], its typed answer: what the API's read of a resource answers from.
    pub async fn tool_structured(&self, name: &str, arguments: &Value) -> Value {
        self.tool_calling(
            name,
            arguments,
            json!({"so.tilo.mcp": {"structured": true}}),
        )
        .await
    }

    async fn tool_calling(&self, name: &str, arguments: &Value, meta: Value) -> Value {
        let mut params = json!({"name": name, "arguments": arguments});
        if !meta.is_null() {
            params["_meta"] = meta;
        }
        let answer = self
            .direct
            .mcp(json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params}))
            .await
            .unwrap();
        // An error the connection answered instead of a result is the call's failure, in its
        // words, as an MCP client shows it: never an empty answer that reads as done.
        match answer.get("error") {
            Some(error) => json!({
                "isError": true,
                "content": [{"type": "text", "text": error["message"].as_str().unwrap_or_default()}],
                "error": error,
            }),
            None => answer["result"].clone(),
        }
    }
}

/// An agent run on the daemon: the MCP session `tilo mcp` serves its client, or the workspace
/// service's session for one turn of it ([`Host::turn_agent`]).
pub struct Agent<H = tilo_runtime::device::services::RuntimeActionProvider> {
    session: tilo_mcp::McpServer<H>,
    calls: std::sync::atomic::AtomicU64,
    /// Whether the connection opened with its client's name, as `tilo mcp` opens it.
    opened: std::sync::atomic::AtomicBool,
}

impl<H: ActionProvider + Send + Sync + 'static> Agent<H> {
    /// The MCP tool `name` with `arguments`: its `tools/call` result.
    pub async fn tool(&self, name: &str, arguments: &Value) -> Value {
        self.tool_calling(name, arguments, Value::Null).await
    }

    /// [`Self::tool`], its typed answer: what the API's read of a resource answers from.
    pub async fn tool_structured(&self, name: &str, arguments: &Value) -> Value {
        self.tool_calling(
            name,
            arguments,
            json!({"so.tilo.mcp": {"structured": true}}),
        )
        .await
    }

    async fn tool_calling(&self, name: &str, arguments: &Value, meta: Value) -> Value {
        let mut params = json!({"name": name, "arguments": arguments});
        if !meta.is_null() {
            params["_meta"] = meta;
        }
        let answer = self.ask("tools/call", params).await;
        answer["result"].clone()
    }

    /// The MCP request `method` with `params`, answered whole. The connection opens with the
    /// client's `initialize` first, as every MCP client does, naming itself as the person's
    /// agent `Claude Code` unless the test's own `initialize` names it.
    pub async fn ask(&self, method: &str, params: Value) -> Value {
        if method == "initialize" {
            self.opened
                .store(true, std::sync::atomic::Ordering::Relaxed);
        } else if !self.opened.swap(true, std::sync::atomic::Ordering::Relaxed) {
            self.session
                .handle(json!({
                    "jsonrpc": "2.0",
                    "id": 0,
                    "method": "initialize",
                    "params": {
                        "protocolVersion": "2025-06-18",
                        "capabilities": {},
                        "clientInfo": {"name": "Claude Code", "version": "2"},
                    },
                }))
                .await
                .unwrap();
        }
        let id = self
            .calls
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        self.session
            .handle(json!({"jsonrpc": "2.0", "id": id, "method": method, "params": params}))
            .await
            .unwrap()
    }
}

/// Another device asking the daemon over the device link.
pub struct Member {
    remote: Arc<RemoteDevice>,
    service: ActionService,
    endpoint: iroh::Endpoint,
    /// The person at their own device, on their own connection to its daemon: whose calls the
    /// device signs as theirs.
    own: Caller,
    /// The certificate this device answers under, where it has one: what a change the host asks
    /// its device to sign is checked against.
    cert: Option<tilo_user_identity::DeviceCert>,
    /// The key the change is signed with, as the device the certificate names.
    signer: SigningKey,
}

impl Member {
    /// This device's key, as its certificate names it: the one its requests are signed with, never
    /// the daemon's it asks.
    #[must_use]
    pub fn device(&self) -> [u8; 32] {
        self.service.device()
    }

    /// This device's endpoint, as it dials a host's terminal streams.
    #[must_use]
    pub fn endpoint(&self) -> &iroh::Endpoint {
        &self.endpoint
    }

    /// `request` as it is, its signature included, followed until it settles.
    pub async fn send(&self, request: InvokeRequest) -> Result<InvocationUpdate, ActionCallError> {
        tilo_test_env::within(
            "the daemon to answer over the device link",
            Arc::clone(&self.remote).invoke_until_settled(request, FOLLOW),
        )
        .await
        .expect("the device link answers")
    }

    /// The current store documents this member can list and read through their own device link,
    /// paired with each document's record address, together with a diagnostic summary of variant
    /// counts and sample top-level keys.
    pub async fn visible_documents(
        &self,
        workspace: &str,
        app: &str,
    ) -> (Vec<(String, Value)>, String) {
        let caller = Caller::visitor(self.device());
        let listed = tilo_test_env::within(
            "the member to list the app's store documents",
            self.remote
                .list(&caller, workspace, &format!("store:{app}")),
        )
        .await
        .expect("the member can list the app's store documents");
        let mut documents = Vec::new();
        let mut reading_count = 0usize;
        let mut read_count = 0usize;
        let mut absent_count = 0usize;
        let mut sample_keys = Vec::new();
        for row in listed {
            let copy = tilo_test_env::within(
                "the member to read a listed document",
                self.remote.read(&caller, &row.address),
            )
            .await
            .expect("the member can read the listed document");
            match copy {
                ResourceCopy::Reading { value, .. } => {
                    reading_count += 1;
                    if let Some(obj) = value.as_object() {
                        sample_keys.extend(obj.keys().take(6).cloned());
                    }
                    documents.push((row.address.record, value));
                }
                ResourceCopy::Read(value) => {
                    read_count += 1;
                    if let Some(obj) = value.as_object() {
                        sample_keys.extend(obj.keys().take(6).cloned());
                    }
                    documents.push((row.address.record, value));
                }
                ResourceCopy::Document(bytes) => {
                    panic!(
                        "unexpected raw ResourceCopy::Document ({} bytes) for {} from RemoteDevice::read",
                        bytes.len(),
                        row.address.record
                    );
                }
                ResourceCopy::Absent => {
                    absent_count += 1;
                }
            }
        }
        let summary = format!(
            "reading={reading_count}, read={read_count}, absent={absent_count}, keys={sample_keys:?}"
        );
        (documents, summary)
    }

    /// The rows of `workspace`'s members' resource as this device reads them over its link.
    pub async fn members(&self, workspace: &str) -> Result<Vec<Value>, ActionCallError> {
        members_over(&self.remote, self.device(), workspace).await
    }

    /// The action at `address` of `provider`, with `arguments`, followed until it settles. A
    /// member-list or settings change is signed by the device that asks: the first ask the host
    /// refuses with `SignatureRequired` is signed on the facts it names and asked again, as the
    /// session client does for every governance call.
    pub async fn call(
        &self,
        provider: &str,
        address: ActionAddress,
        arguments: &Value,
    ) -> Result<InvocationUpdate, ActionCallError> {
        let request = call(provider, address, arguments);
        let mut answer = tilo_test_env::within(
            "the daemon to answer over the device link",
            Arc::clone(&self.remote).invoke_as_until_settled(&self.own, request.clone(), FOLLOW),
        )
        .await
        .expect("the device link answers");
        for _ in 0..4 {
            let Err(ActionCallError::SignatureRequired(facts)) = &answer else {
                break;
            };
            let Some(cert) = &self.cert else {
                break;
            };
            let Ok(again) = tilo_peer_state::asked_signing::signed_again(
                &request,
                facts,
                (cert, &self.signer),
                tilo_clock::wall(),
            )
            .await
            else {
                break;
            };
            answer = tilo_test_env::within(
                "the daemon to answer over the device link",
                Arc::clone(&self.remote).invoke_until_settled(again, FOLLOW),
            )
            .await
            .expect("the device link answers");
        }
        answer
    }
}

/// The rows of `workspace`'s members' resource (`tilo.workspace/members`) as
/// the device `device` reads them over its link `remote`, or why it may not.
pub async fn members_over(
    remote: &RemoteDevice,
    device: [u8; 32],
    workspace: &str,
) -> Result<Vec<Value>, ActionCallError> {
    let address = ResourceAddress {
        workspace: workspace.to_owned(),
        app: WORKSPACE_GOVERNANCE_PROVIDER.to_owned(),
        record: tilo_resource_store::WORKSPACE_MEMBERS_ID.to_owned(),
    };
    // The link says who asks, whatever caller is named here.
    let nobody = Caller::visitor(device);
    let read = remote.read(&nobody, &address);
    match tilo_test_env::within("the daemon to answer over the device link", read).await? {
        ResourceCopy::Reading { value, .. } => Ok(value["people"].as_array().unwrap().clone()),
        other => panic!("the workspace's people read as {other:?}"),
    }
}

/// A device of another person's, `label`, whom no workspace here knows: one an invitation brings
/// in.
#[must_use]
pub fn stranger(label: &str) -> (SigningKey, DeviceCert) {
    let root = random_key();
    let person = root.verifying_key().to_bytes();
    certified(&root, person, label, DeviceCapabilities::member())
}

/// An endpoint of `key`'s, reached through the relays this machine's devices use: another
/// computer, dialling from a network of its own.
pub async fn endpoint(key: &SigningKey) -> iroh::Endpoint {
    iroh::Endpoint::builder(iroh::endpoint::presets::Minimal)
        .secret_key(iroh::SecretKey::from_bytes(&key.to_bytes()))
        .relay_mode(iroh::RelayMode::Custom(
            tilo_endpoint_reachability::relays().relays,
        ))
        .bind()
        .await
        .unwrap()
}

fn random_key() -> SigningKey {
    let mut secret = [0; 32];
    getrandom::fill(&mut secret).unwrap();
    SigningKey::from_bytes(&secret)
}

/// The caller a page's link takes the key `cert` certifies as, opening pages in `workspace`, and
/// the certificate it proved.
#[must_use]
pub fn linked(cert: &DeviceCert, workspace: &str) -> (Caller, DeviceCert) {
    let caller =
        tilo_workspace_service::service::local_caller(cert).in_workspace(workspace.to_owned());
    (caller, cert.clone())
}

/// A new key `label` of the person whose root `root` is, certified with `capabilities`.
pub fn certified(
    root: &dyn tilo_user_identity::StatementSigner,
    person: [u8; 32],
    label: &str,
    capabilities: DeviceCapabilities,
) -> (SigningKey, DeviceCert) {
    let key = random_key();
    // Issued a minute ago: a check reads the clock in whole milliseconds, and a certificate
    // issued later than the check's own now is not valid yet.
    let now = tilo_clock::unix_now_ns().saturating_sub(60 * 1_000_000_000);
    let mut cert = DeviceCert {
        user_public_key: person,
        device_public_key: key.verifying_key().to_bytes(),
        device_label: label.into(),
        capabilities,
        issued_at_ns: now,
        expires_at_ns: Some(now.saturating_add(24 * 60 * 60 * 1_000_000_000)),
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, root).unwrap();
    (key, cert)
}

/// The target of `app`'s `action` on its own record in the daemon's workspace: the address an
/// agent's path, a view's button and `tilo do` all reach, whatever language the app is written in.
#[must_use]
pub fn app_action(host: &Host, app: &str, resource: &str, action: &str) -> RemoteActionTarget {
    application_action_target(host.workspace(), app, resource, action)
}

/// The daemon's workspace starts `app` with no window, as the workspace's own `start` does: the
/// answer names the instance that runs, and the app opens its own record there.
///
/// # Panics
///
/// When the dispatch does not answer at all.
pub async fn start_app(host: &Host, app: &str) -> Result<Value, ActionCallError> {
    let target = RemoteActionTarget {
        provider: workspace_provider(host.workspace()),
        address: ActionAddress::new(
            format!("{APPLICATION_RESOURCE_PREFIX}{app}"),
            APPLICATION_START_ACTION,
        ),
    };
    output(host, target, Value::Null)
        .await
        .map(|output| output.value.unwrap_or_default())
}

/// What the person's own dispatch answers a call of `target` with `arguments` (an object, or
/// `null`), followed to its end: its whole output, or why it did not run.
///
/// # Panics
///
/// When the dispatch does not answer at all.
pub async fn output(
    host: &Host,
    target: RemoteActionTarget,
    arguments: Value,
) -> Result<ActionOutput, ActionCallError> {
    let caller = host.caller();
    let provider = host.dispatch();
    let request = InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target,
        argument: match &arguments {
            Value::Object(map) => InvokeArgument::Json(map.clone()),
            _ => InvokeArgument::None,
        },
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    };
    let invocation = request.invocation;
    let receipt = provider
        .invoke(&caller, request)
        .await
        .expect("the dispatch answers")?;
    let status = receipt.status;
    let deadline = tilo_test_env::hang_deadline();
    while matches!(status, ReceiptStatus::Accepted) {
        assert!(
            std::time::Instant::now() < deadline,
            "the call never settled"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
        let Some(state) = provider.observe(&caller, &invocation) else {
            continue;
        };
        match state.update {
            InvocationUpdate::Succeeded { output, .. } => return Ok(output),
            InvocationUpdate::Failed { error, .. } => {
                return Err(ActionCallError::Refused {
                    reason: error.message,
                });
            }
            InvocationUpdate::Cancelled { .. } => {
                return Err(ActionCallError::Refused {
                    reason: "the call was cancelled".into(),
                });
            }
            _ => {}
        }
    }
    match status {
        ReceiptStatus::Completed { output } => Ok(output),
        ReceiptStatus::Failed { error } => Err(ActionCallError::Refused {
            reason: error.message,
        }),
        ReceiptStatus::Rejected { error } => Err(error),
        ReceiptStatus::Cancelled { .. } => Err(ActionCallError::Refused {
            reason: "the call was cancelled".into(),
        }),
        ReceiptStatus::Accepted => Err(ActionCallError::Unavailable {
            reason: "the call never settled".into(),
        }),
    }
}

/// The record `app` keeps at `record` in the daemon's workspace, read through the device's one
/// record reader as `tilo_read <app>/<record>` reads it: the record's entry with its
/// content under `value`, or `absent` when nothing was ever written to it.
///
/// # Panics
///
/// When the dispatch reads no records.
pub async fn record(host: &Host, app: &str, record: &str) -> Result<Value, ActionCallError> {
    let reads = host
        .dispatch()
        .resource_reads()
        .ok_or_else(|| ActionCallError::Unavailable {
            reason: "the dispatch reads no records".into(),
        })?;
    let read = ResourceReadRequest {
        workspace: host.workspace().to_owned(),
        app: app.to_owned(),
        record: record.to_owned(),
        joined: false,
        after: None,
        wait_ms: None,
        answer: ReadAnswer::Reading,
    };
    let answer = answered(reads, &host.caller(), read).await?;
    Ok(answer["records"].get(0).cloned().unwrap_or(Value::Null))
}

/// The catalogue page the person's dispatch answers for `app`: the actions its running process
/// publishes now, and those its signed manifest offers while it is closed.
///
/// # Panics
///
/// When the dispatch does not answer at all.
pub async fn listed(host: &Host, app: &str) -> Result<CataloguePage, ActionCallError> {
    let query = CatalogueQuery {
        app_id: Some(app.to_owned()),
        max_results: MAX_CATALOGUE_PAGE,
        ..CatalogueQuery::default()
    };
    host.dispatch()
        .query(&host.caller(), query)
        .await
        .expect("the dispatch answers")
}

/// The record `app`'s running process opened in the daemon's workspace, as its live connection
/// names it: `Some("")` for the app's package-primary record, `None` when the app runs no record.
#[must_use]
pub fn running_record(page: &CataloguePage, workspace: &str, app: &str) -> Option<String> {
    page.providers
        .iter()
        .find(|provider| {
            provider.app_id == app
                && provider.workspace == workspace
                && provider.provider.parse::<u64>().is_ok()
        })
        .map(|provider| provider.document_id.clone())
}

/// A call of the action at `address` of `provider` with `arguments` (an object, or `null`).
#[must_use]
pub fn call(provider: &str, address: ActionAddress, arguments: &Value) -> InvokeRequest {
    InvokeRequest {
        asks: false,
        invocation: InvocationId::new(),
        target: RemoteActionTarget {
            provider: provider.to_owned(),
            address,
        },
        argument: match arguments {
            Value::Object(map) => InvokeArgument::Json(map.clone()),
            _ => InvokeArgument::None,
        },
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
    }
}

/// An answer of the API whole: its bytes, read to its end.
pub async fn whole(answer: tilo_api::Reply) -> Vec<u8> {
    use http_body_util::BodyExt as _;
    let Ok(whole) = answer.into_body().collect().await;
    whole.to_bytes().to_vec()
}

/// An answer of the API: its status, and the JSON it answered (`null` for none, a string for a
/// body that is no JSON, `null` for a stream of events).
pub async fn json_of(answer: tilo_api::Reply) -> (u16, Value) {
    let status = answer.status().as_u16();
    let streams = answer
        .headers()
        .get("content-type")
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("text/event-stream"));
    if streams {
        return (status, Value::Null);
    }
    let bytes = whole(answer).await;
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
    };
    (status, value)
}

/// A stream of server-sent events the API answered, its chunks of data in order.
pub struct Chunks(tokio::sync::Mutex<Option<tilo_api::Body>>);

impl Chunks {
    /// The next chunk of data, or `None` once the stream ended.
    pub async fn next(&self) -> Option<Vec<u8>> {
        use http_body_util::BodyExt as _;
        let mut body = self.0.lock().await;
        loop {
            let Some(frame) = body.as_mut()?.frame().await else {
                *body = None;
                return None;
            };
            let Ok(frame) = frame;
            if let Ok(data) = frame.into_data()
                && !data.is_empty()
            {
                return Some(data.to_vec());
            }
        }
    }
}

/// The element number (`data-p`) of the button on `body` whose label is `label`.
pub fn button_labelled(body: &str, label: &str) -> Option<u32> {
    body.split("<button").skip(1).find_map(|button| {
        let (tag, rest) = button.split_once('>')?;
        let text = rest.split("</button>").next().unwrap_or_default();
        let attribute = |name: &str| {
            let (_, value) = tag.split_once(&format!("{name}=\""))?;
            value.split('"').next()
        };
        let named = attribute("aria-label") == Some(label) || text.trim() == label;
        named.then(|| attribute("data-p")?.parse().ok()).flatten()
    })
}

/// The text of an MCP tool's result, and whether it failed.
pub fn said(result: &Value) -> (String, bool) {
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result["isError"].as_bool().unwrap_or(false))
}

/// The action `resource#action` with `args`, as the device's own agent runs it through the
/// tool surface `tilo do` drives; its typed answer, which must say it ran.
pub async fn act(agent: &Agent, resource: &str, action: &str, args: &Value) -> Value {
    let answer = agent
        .tool_structured(
            "tilo_do",
            &json!({"path": format!("{resource}#{action}"), "args": args}),
        )
        .await;
    assert_ne!(
        answer["isError"], true,
        "{resource}#{action} {args}: {answer}"
    );
    answer["structuredContent"].clone()
}

/// Answer the person's question waiting in `record` (`<workspace>/<record>`, as `tilo_status`
/// names where a call waits) on their own shell's connection, as they answer its card:
/// `approve` or `decline`.
pub async fn answer_ask(host: &Host, record: &str, resolution: &str) {
    let (workspace, record) = record.split_once('/').expect("<workspace>/<record>");
    let (own, person) = host
        .daemon()
        .own_shell_in(workspace)
        .expect("the person's shell reaches their workspace");
    let receipt = own
        .invoke(
            &person,
            call(
                tilo_actions::remote::WORKSPACE_INVOCATIONS_PROVIDER,
                tilo_actions::ActionAddress::new(record, "resolve"),
                &json!({"resolution": resolution}),
            ),
        )
        .await
        .expect("the dispatch answers")
        .unwrap_or_else(|error| panic!("the person's answer is taken: {error:?}"));
    assert!(
        matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "the person's answer is done: {receipt:?}"
    );
}

/// The address of what `answer`, a call that made one thing, names, under the app `app` that
/// made it: the path the tools take it at.
pub fn made_address(answer: &Value, app: &str) -> String {
    let shown = |resource: &str| {
        resource
            .strip_prefix("tl:")
            .and_then(|rest| rest.split_once(':'))
            .map_or_else(|| resource.to_owned(), |(app, id)| format!("{app}/{id}"))
    };
    for field in ["resources", "made"] {
        if let Some(entry) = answer[field].as_array().and_then(|made| made.first()) {
            if let Some(address) = entry["address"].as_str().or_else(|| entry["path"].as_str()) {
                return shown(address);
            }
            if let Some(id) = entry.as_str() {
                return shown(id);
            }
            if let Some(id) = entry["id"].as_str() {
                return format!("{app}/{id}");
            }
        }
    }
    panic!("the call names what it made: {answer}")
}

/// `app` started in the workspace with no window, as the workspace's own start does: its records'
/// actions are answered there from then on.
pub async fn open_app(host: &Host, app: &str) {
    start_app(host, app)
        .await
        .unwrap_or_else(|refused| panic!("the workspace starts {app}: {refused:?}"));
}
