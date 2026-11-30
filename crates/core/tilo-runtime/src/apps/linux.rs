//! Launching through `tilo-launcher` on Linux.
//!
//! The launcher finds session services only at
//! `$XDG_RUNTIME_DIR/tilo/services/<name>.sock`, and document media at
//! `TILO_FS_BLOB_SOCKET`. The profile binds its sockets in a directory of its
//! own, short enough for a socket's address, so each launch hands the launcher a
//! private runtime directory beside them whose `tilo/services` links to the
//! sockets. It never sits inside the profile: a person's profile path is as deep
//! as their home and state keep it, and a socket there would not fit. The
//! launcher connects and authenticates each service itself, exactly as under
//! the desktop session; nothing it checks is relaxed.

use super::{Apps, Launch};
use crate::daemon::Sockets;
use app_catalogue::apps::InstalledApp;
use std::{
    io,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

/// The program a workspace's render service runs as: this daemon's executable, once its entry
/// point named it ([`render_services_run_as`]). A daemon a test runs in-process names none, and
/// serves no render broker. A static musl build carries no render service, so none is named.
#[cfg(not(target_env = "musl"))]
static RENDER_PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// The render broker this daemon serves, once a window needed it with no session serving one.
#[cfg(not(target_env = "musl"))]
static RENDERS_SERVED: std::sync::Mutex<Option<tilo_render_service::host::Broker>> =
    std::sync::Mutex::new(None);

/// A workspace's render service runs as `program` in its own mode ([`tilo_render_service::dispatch`]).
#[cfg(not(target_env = "musl"))]
pub(crate) fn render_services_run_as(program: PathBuf) {
    let _ = RENDER_PROGRAM.set(program);
}

/// Serve the render broker a tilolang window draws through, as a session does, while no session
/// serves it: a window this daemon opens on another desktop's display draws through its
/// workspace's render service exactly as under a session. Its services draw on the GPU the
/// firmware brought the display up on ([`tilo_render_service::host::boot_render_node`]), the
/// one a desktop composites on, and on the CPU where there is none.
#[cfg(not(target_env = "musl"))]
pub(super) fn serve_renders() {
    use tilo_lock::MutexRecover as _;
    let Some(program) = RENDER_PROGRAM.get() else {
        return;
    };
    // Held while starting, so two windows opening at once start one broker.
    let mut broker = RENDERS_SERVED.lock_recover();
    if broker.is_some() || tilo_render_service::host::served() {
        return;
    }
    let node = tilo_render_service::host::boot_render_node();
    *broker = tilo_render_service::host::Broker::start(
        std::collections::BTreeSet::new(),
        node.clone(),
        program.clone(),
    )
    .inspect(
        |_| tracing::info!(node = ?node, "serving the apps' render broker: no session serves one"),
    )
    .inspect_err(|error| tracing::warn!(%error, "the apps' render broker is unavailable"))
    .ok();
    drop(broker);
}

/// The launcher's view of `XDG_RUNTIME_DIR`, beside the daemon's service sockets.
const LAUNCH_RUNTIME_DIR: &str = "launch";
/// A Unix socket path longer than this cannot be connected (`sun_path`).
const MAX_SOCKET_PATH: usize = 107;

pub(super) fn launch(
    apps: &Apps,
    app: &InstalledApp,
    workspace: &str,
    sockets: &Sockets,
    original: &super::original::OriginalLaunch,
    shows: super::Shows,
    open: Option<&str>,
    runs: &super::Runs,
) -> Result<Launch, String> {
    // A tilolang app's instance runs in the app's tilolang process; its window is a spare window
    // process bound to that instance, as a session's is.
    let manifest = launcher::manifest::read_manifest(&app.manifest_path)
        .map_err(|error| format!("refusing to launch {}: {error}", app.app_id))?;
    if shows == super::Shows::Window
        && manifest
            .entrypoint
            .runtime
            .as_deref()
            .is_some_and(launcher::manifest::is_tilolang)
    {
        let hosted = apps.hosted_window(&app.app_id, workspace)?;
        return window(apps, (app, workspace), (&manifest, original), hosted);
    }
    spawn(
        apps,
        (app, workspace),
        (sockets, original),
        (shows, open),
        runs,
    )
}

/// Start the launcher for [`launch`].
fn spawn(
    apps: &Apps,
    (app, workspace): (&InstalledApp, &str),
    (sockets, original): (&Sockets, &super::original::OriginalLaunch),
    (shows, open): (super::Shows, Option<&str>),
    runs: &super::Runs,
) -> Result<Launch, String> {
    let (mut command, launcher, grants) = command(apps, app, workspace, sockets, original, None)?;
    // What this device's timing diagnostics ask of the app: each flag in the launch's
    // environment, and removed where it is measured with none, so the daemon's own never
    // reaches it. The app host is handed the command's environment, so one place covers both
    // launchers.
    for (name, value) in crate::device::diagnostics::begun(&app.app_id, workspace) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    // A held connection runs with no person's session to start it, so where this daemon runs as
    // the device's own account the app host starts it, as an account of its own: never this one.
    let host = apps
        .app_host
        .as_deref()
        .filter(|_| matches!(shows, super::Shows::Connection));
    if host.is_none()
        && let Some(grants) = &grants
    {
        command.arg("--capabilities").arg(grants);
    }
    if let Some(window) = runs.window {
        // The tab the shell holds for this launch: the app's window takes it.
        command.env("TILO_CONTINUITY_INSTANCE", window.to_string());
    }
    // The record the call named, handed to the app as its window's is: it opens it, or founds it
    // when nothing wrote it yet.
    if let Some(uri) = open {
        command.arg("--open-uri").arg(uri);
    }
    // The connection to the app's origin connector, handed to the process running the app's code
    // here: it reaches the service the device runs, as a hosted instance is handed its own.
    let origin_reader = runs
        .origin
        .as_ref()
        .map(|origin| {
            origin
                .try_clone()
                .map_err(|error| format!("the origin connection: {error}"))
        })
        .transpose()?;
    if shows == super::Shows::Nothing {
        // The toolkit's loop runs the app's code even drawing nothing, and the first window the
        // shell asks of the process takes its place, so it is handed the display where this
        // device has one. Where it has none (a server, nobody signed in), the app's own loop
        // takes its actions all the same. It ends after the idle time a tilolang process does;
        // the dispatch starts it again.
        if let Ok(socket) = wayland_socket() {
            command.arg("--wayland-socket").arg(socket);
        }
        command
            .env(tilo_process_services::process::NO_WINDOW_ENV, "1")
            .env(
                tilo_process_services::process::NO_WINDOW_IDLE_ENV,
                crate::IDLE.as_secs().to_string(),
            );
    } else if shows == super::Shows::Connection {
        // No display and no idle end: it keeps the app's connection until the device stops it.
        command.env(tilo_process_services::process::NO_WINDOW_ENV, "1");
    } else {
        command.arg("--wayland-socket").arg(wayland_socket()?);
    }
    if origin_reader.is_some() {
        command.arg("--tilolang-origin-reader");
    }
    // A launch the app host starts reaches none of this daemon's sockets: the daemon hands it
    // each connection, and the launch names them to take them.
    let handing = host
        .map(|_| Handing::for_launch(app, workspace, sockets, shows == super::Shows::Connection));
    for name in handing.iter().flat_map(Handing::names) {
        command.arg("--handed-service").arg(name);
    }
    start(
        host,
        app,
        (command, &launcher, grants.as_deref()),
        handing,
        origin_reader,
        None,
    )
}

/// Start `command`, the launcher's command for `app`, held at its launch hold until the launch is
/// recorded: by the app host at `host`, released with what `handing` makes for it, or as this
/// daemon's own child, where it runs as its person. `origin_reader` goes with its release;
/// `heard` hears what it says on its error output, which then goes nowhere else.
fn start(
    host: Option<&Path>,
    app: &InstalledApp,
    (mut command, launcher, grants): (Command, &Path, Option<&Path>),
    handing: Option<Handing>,
    origin_reader: Option<std::os::fd::OwnedFd>,
    heard: Option<std::io::PipeWriter>,
) -> Result<Launch, String> {
    if let (Some(host), Some(handing)) = (host, handing) {
        return hosted(host, app, (&command, grants), handing, origin_reader, heard);
    }
    // The launcher waits here until the caller has recorded its pid, so it
    // can never connect before the broker could attest it.
    let registration = launcher::launch_hold::install(&mut command)
        .map_err(|error| format!("refusing to launch: the launcher's launch hold: {error}"))?;
    // What the program says before it ends is what a start that ends as it starts answers: the
    // sandbox's refusal, a missing runtime, an app that cannot load its module.
    command.stderr(std::process::Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", launcher.display()))?;
    Ok(Launch {
        stderr: said_by(&mut child, heard),
        pid: child.id(),
        child: super::Running::Here(child),
        registration: Some(registration),
        origin_reader,
        _link: None,
        window_link: None,
    })
}

/// Open the window of `app`'s instance `hosted` in `workspace` on the person's own Wayland
/// display, where no Tilo session draws it: the spare window process a session starts
/// (`tilo-launcher tilolang-window`, in the same sandbox), handed a connection to the display and
/// bound over its link to the app and the instance, exactly as a session binds one
/// (`tilolang_process::window::spare`). The launcher waits at its launch hold until the launch is
/// recorded, and is handed the link with its release.
pub(super) fn window(
    apps: &Apps,
    (app, workspace): (&InstalledApp, &str),
    (manifest, original): (
        &launcher::manifest::ManifestView,
        &super::original::OriginalLaunch,
    ),
    hosted: super::instances::HostedWindow,
) -> Result<Launch, String> {
    use runtime_portal::process_link::{Binding, Packet as _, ToProcess, WindowRequest};
    let refuse = |why: String| format!("refusing to open {}'s window: {why}", app.app_id);
    let runtime = launcher::manifest::code_runtime(manifest, &app.payload_root)
        .ok_or_else(|| refuse("it is no tilolang app".to_owned()))?;
    let app_runtime = manifest
        .runtime
        .as_deref()
        .ok_or_else(|| refuse("it names no Tilo runtime".to_owned()))?;
    let (module, surface) = window_files(&original.installed).map_err(refuse)?;
    let display = tilo_socket::connect(&wayland_socket()?)
        .map_err(|error| refuse(format!("the Wayland display: {error}")))?;
    let (ours, theirs) = runtime_portal::process_link::pair()
        .map_err(|error| refuse(format!("its link: {error}")))?;
    let (surface, surface_hash) = surface.map_or((None, None), |(fd, hash)| (Some(fd), Some(hash)));
    [
        ToProcess::Display {
            wayland: std::os::fd::OwnedFd::from(display),
        },
        ToProcess::Patch {
            instance: hosted.instance,
            patch: hosted.patch,
            presses: hosted.presses,
        },
        ToProcess::Bind {
            binding: Box::new(Binding {
                app: app.app_id.to_string(),
                workspace: workspace.to_owned(),
                surface_hash,
                window: WindowRequest {
                    instance: hosted.instance,
                    reveal: None,
                    open: None,
                    visitor: false,
                },
            }),
            module,
            // No shell runs beside it.
            shell_ui: None,
            surface,
        },
    ]
    .into_iter()
    .try_for_each(|packet| packet.send(&ours))
    .map_err(|error| refuse(format!("its link: {error}")))?;
    let launcher = resolve_launcher(&apps.launcher_candidates)?;
    let mut command = Command::new(&launcher);
    command
        .arg(launcher::run::tilolang_window::SUBCOMMAND)
        .args(["--runtime", runtime, "--app-runtime", app_runtime])
        .arg("--workspace-id")
        .arg(workspace);
    if !package_store::dev_env::DEV_ENV_OVERRIDES {
        for name in launcher::dev_env::DEV_OVERRIDE_VARS {
            command.env_remove(name);
        }
    }
    // The window process draws the app's first frame, so it is measured as the app is.
    for (name, value) in crate::device::diagnostics::begun(&app.app_id, workspace) {
        match value {
            Some(value) => command.env(name, value),
            None => command.env_remove(name),
        };
    }
    let registration = launcher::launch_hold::install(&mut command)
        .map_err(|error| refuse(format!("the launcher's launch hold: {error}")))?;
    command.stderr(Stdio::piped());
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", launcher.display()))?;
    drop(command);
    Ok(Launch {
        stderr: said_by(&mut child, None),
        pid: child.id(),
        child: super::Running::Here(child),
        registration: Some(registration),
        origin_reader: None,
        _link: Some(ours),
        window_link: Some(theirs),
    })
}

/// What a window of `installed` is bound with, read through its signed record as a session reads
/// it: its compiled module and its `surface.toml` with the file's hash, each in a sealed memfd.
fn window_files(
    installed: &package_store::registry::InstalledPackage,
) -> Result<(std::os::fd::OwnedFd, Option<(std::os::fd::OwnedFd, String)>), String> {
    let mut files = package_store::integrity::signed_files(
        installed,
        &[
            runtime_portal::process_link::MODULE_FILE,
            package_store::integrity::SURFACE_FILE,
        ],
    )
    .map_err(|error| format!("its package: {error}"))?
    .into_iter();
    let (module, surface) = (files.next().flatten(), files.next().flatten());
    let module = module.ok_or("its module is not the one its package signed")?;
    let sealed = |name: &str, bytes: &[u8]| {
        tilo_render_protocol::shm::sealed_blob(name, bytes)
            .map_err(|error| format!("its {name}: {error}"))
    };
    let surface = match surface {
        Some(bytes) => Some((
            sealed("surface", &bytes)?,
            blake3::hash(&bytes).to_hex().to_string(),
        )),
        None => None,
    };
    Ok((sealed("module", &module)?, surface))
}

/// What `child` says on its standard error, heard as [`hearing`] hears it.
fn said_by(
    child: &mut std::process::Child,
    heard: Option<std::io::PipeWriter>,
) -> std::sync::Arc<std::sync::Mutex<String>> {
    let (stderr, mut hear) = hearing(heard);
    if let Some(mut pipe) = child.stderr.take() {
        std::thread::Builder::new()
            .name("app-start-stderr".into())
            .spawn(move || {
                use std::io::Read as _;
                let mut chunk = [0_u8; 512];
                while let Ok(read) = pipe.read(&mut chunk) {
                    let Some(read_bytes) = chunk.get(..read).filter(|bytes| !bytes.is_empty())
                    else {
                        break;
                    };
                    hear(read_bytes);
                }
            })
            .ok();
    }
    stderr
}

/// What a launch says on its error output, kept (bounded) to answer a start that ends as it
/// starts, and what hears the rest: `heard` where its caller reads it, otherwise the daemon's own
/// standard error, its log among them, as when the app wrote there itself. A measured launch's
/// first-frame line is taken from it on the way ([`crate::device::diagnostics::heard`]).
fn hearing(
    mut heard: Option<std::io::PipeWriter>,
) -> (
    std::sync::Arc<std::sync::Mutex<String>>,
    impl FnMut(&[u8]) + Send + 'static,
) {
    let stderr = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let captured = std::sync::Arc::clone(&stderr);
    // The line being read: an app's log line may arrive in pieces.
    let mut line = String::new();
    (stderr, move |bytes: &[u8]| {
        use std::io::Write as _;
        match heard.as_mut() {
            Some(heard) => {
                let _ = heard.write_all(bytes);
            }
            None => {
                let _ = std::io::stderr().write_all(bytes);
            }
        }
        let mut said = captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if said.len() < 8192 {
            said.push_str(&String::from_utf8_lossy(bytes));
        }
        drop(said);
        line.push_str(&String::from_utf8_lossy(bytes));
        while let Some(end) = line.find('\n') {
            let read: String = line.drain(..=end).collect();
            crate::device::diagnostics::heard(read.trim_end());
        }
        // A line that never ends is no line: keep the tail bounded.
        if line.len() > 8192 {
            line.clear();
        }
    })
}

/// The connections this daemon hands a launch the app host starts ([`runtime_portal::app_host::Handed`]),
/// in place of the sockets it would connect: the identity and document-media services' made at
/// once, their scope named; its native line and its collaboration connection made once the launch
/// is recorded ([`Self::bind`]), as that launch.
pub(super) struct Handing {
    handed: runtime_portal::app_host::Handed,
    native: bool,
    collab: Option<std::path::PathBuf>,
}

impl Handing {
    /// What `app`'s launch in `workspace` is handed of the profile's `sockets`: what its launcher
    /// would connect there, as the manifest declares it, its collaboration service only where
    /// `collab` (a connector keeps none of the app's records).
    fn for_launch(app: &InstalledApp, workspace: &str, sockets: &Sockets, collab: bool) -> Self {
        use launcher::services::{COLLAB_SERVICE, NATIVE_SERVICE};
        let services = &app.manifest.sandbox.services;
        let app_id = app.app_id.as_str();
        // Where a service does not answer, the launch goes without it, as a launcher that
        // connects the service itself does.
        let identity = launcher::services::connect_identity(&sockets.identity, app_id, workspace)
            .inspect_err(
                |error| tracing::warn!(app_id, %error, "the identity service is unavailable"),
            )
            .ok();
        let blobs = launcher::services::connect_blobs(&sockets.content(), app_id, workspace)
            .inspect_err(|error| tracing::warn!(app_id, %error, "document media is unavailable"))
            .ok()
            .flatten();
        Self {
            handed: runtime_portal::app_host::Handed {
                native: None,
                collab: None,
                identity,
                blobs,
            },
            native: services.contains_key(NATIVE_SERVICE),
            collab: (collab && services.contains_key(COLLAB_SERVICE))
                .then(|| sockets.collab.clone()),
        }
    }

    /// The services the launch takes from its release, in the order it hands them.
    fn names(&self) -> impl Iterator<Item = &'static str> {
        let handing = [
            self.native,
            self.collab.is_some(),
            self.handed.identity.is_some(),
            self.handed.blobs.is_some(),
        ];
        runtime_portal::app_host::Handed::ORDER
            .into_iter()
            .zip(handing)
            .filter_map(|(name, handing)| handing.then_some(name))
    }

    /// Make the connections bound to the launch `pid` that `apps` recorded as `app` in
    /// `workspace`: its native line, answered as that launch, and its collaboration connection,
    /// which the service admits as that launch's once.
    pub(super) fn bind(
        &mut self,
        apps: &Apps,
        pid: u32,
        (app, workspace): (&str, &str),
    ) -> Result<(), String> {
        if self.native {
            self.handed.native = Some(
                apps.instances
                    .own_line(pid, app, workspace)
                    .map_err(|error| format!("its native line: {error}"))?,
            );
        }
        if let Some(socket) = &self.collab {
            apps.launching_as(Some(pid), app, workspace);
            let made = tilo_files::native::socket::connect(socket).and_then(|mut stream| {
                launcher::services::write_collab_handoff(&mut stream, app, workspace)?;
                Ok(stream)
            });
            match made {
                Ok(stream) => {
                    self.handed.collab = Some(runtime_portal::packet::descriptor_of(stream));
                }
                Err(error) => {
                    apps.not_launching(pid);
                    return Err(format!("its collaboration connection: {error}"));
                }
            }
        }
        Ok(())
    }

    /// The connections, once [`Self::bind`] made them.
    pub(super) fn take(&mut self) -> runtime_portal::app_host::Handed {
        std::mem::take(&mut self.handed)
    }
}

/// Have the app host at `host` start `command`, the launcher's command for `app`, as it would run
/// here: the daemon's own settings the launcher reads, the command's own, and the grants file
/// `grants` as its content. The launcher waits at its launch hold until the launch is recorded
/// and released with what `handing` makes for it.
fn hosted(
    host: &Path,
    app: &InstalledApp,
    (command, grants): (&Command, Option<&Path>),
    handing: Handing,
    origin_reader: Option<std::os::fd::OwnedFd>,
    heard: Option<std::io::PipeWriter>,
) -> Result<Launch, String> {
    use std::os::unix::ffi::OsStrExt as _;
    let bytes = |value: &std::ffi::OsStr| value.as_bytes().to_vec();
    let mut order =
        runtime_portal::app_host::Order::new(Path::new(command.get_program()), command.get_args());
    // What the launcher reads of the daemon's own environment, as it inherited it when the daemon
    // started it, then the command's own. Its runtime directory is the host's.
    order.env = std::env::vars_os()
        .filter(|(name, _)| {
            name.to_str()
                .is_some_and(|name| name.starts_with("TILO_") || name == "RUST_LOG")
        })
        .map(|(name, value)| (bytes(&name), Some(bytes(&value))))
        .chain(
            command
                .get_envs()
                .filter(|(name, _)| {
                    *name != "XDG_RUNTIME_DIR" && *name != launcher::services::BLOB_SOCKET_ENV
                })
                .map(|(name, value)| (bytes(name), value.map(bytes))),
        )
        .collect();
    order.grants = grants
        .map(std::fs::read)
        .transpose()
        .map_err(|error| format!("refusing to launch {}: its grants: {error}", app.app_id))?;
    let (stderr, hear) = hearing(heard);
    let hosted = runtime_portal::app_host::order(host, order, hear).map_err(|error| {
        format!(
            "could not start {} through this device's app host at {}: {error}",
            app.app_id,
            host.display()
        )
    })?;
    Ok(Launch {
        stderr,
        pid: hosted.pid(),
        child: super::Running::Hosted {
            hosted,
            released: false,
            handing,
        },
        registration: None,
        origin_reader,
        _link: None,
        window_link: None,
    })
}

/// Start `app`'s connector for `origin` in `workspace`: the app's own launch with no window
/// (`tilo-launcher run --tilolang-connector <origin>`), in the sandbox its signed manifest
/// declares for that origin, held until it is recorded and then handed `socket` as its own
/// service with its release, started as every launch of the app is ([`start`]). Answered with
/// what it says on its error output.
pub(super) fn connector(
    apps: &Apps,
    app: &InstalledApp,
    workspace: &str,
    sockets: &Sockets,
    original: &super::original::OriginalLaunch,
    (origin, socket): (&str, std::os::fd::BorrowedFd<'_>),
) -> Result<(Launch, std::io::PipeReader), String> {
    let (mut command, launcher, grants) =
        command(apps, app, workspace, sockets, original, Some(origin))?;
    let host = apps.app_host.as_deref();
    if host.is_none()
        && let Some(grants) = &grants
    {
        command.arg("--capabilities").arg(grants);
    }
    // A connector draws nothing, opens nothing and reads no record: no display goes with it, and
    // it keeps none of the app's records, so no collaboration connection either. Its origin went
    // in [`command`]'s launcher arguments, where the launcher reads it.
    let handing = host.map(|_| Handing::for_launch(app, workspace, sockets, false));
    for name in handing.iter().flat_map(Handing::names) {
        command.arg("--handed-service").arg(name);
    }
    let socket = socket
        .try_clone_to_owned()
        .map_err(|error| format!("{}'s connector has no socket: {error}", app.app_id))?;
    // What a launch that fails says is read by the caller, to answer why it did not come up.
    let (heard, said) = std::io::pipe()
        .map_err(|error| format!("{}'s connector is heard by nothing: {error}", app.app_id))?;
    let launch = start(
        host,
        app,
        (command, &launcher, grants.as_deref()),
        handing,
        Some(socket),
        Some(said),
    )?;
    Ok((launch, heard))
}

/// The launcher's command for `app` in `workspace`, as installed, with the profile's services,
/// the launcher it runs, and the file of the person's grants for it, which the caller hands on
/// (`--capabilities`): a window or a connector adds its own.
/// The launcher's command for `app` in `workspace`, as installed, with the profile's services,
/// the launcher it runs, and the file of the person's grants for it, which the caller hands on
/// (`--capabilities`): a window or a connector adds its own. A connector launch names its origin
/// here, in the launcher's own arguments: the launcher reads it to give the process the sandbox
/// its manifest declares for that origin, and names it to the process in the variable the origin
/// contract uses ([`runtime_portal::origin_connector::ORIGIN_ENV`]).
fn command(
    apps: &Apps,
    app: &InstalledApp,
    workspace: &str,
    sockets: &Sockets,
    original: &super::original::OriginalLaunch,
    connector: Option<&str>,
) -> Result<(Command, PathBuf, Option<PathBuf>), String> {
    let launcher = resolve_launcher(&apps.launcher_candidates)?;
    let runtime_dir = service_directory(sockets)
        .map_err(|error| format!("refusing to launch: the launcher's services: {error}"))?;
    let mut command = Command::new(&launcher);
    command.args(
        launcher::command::RunArgs {
            manifest: app.manifest_path.clone(),
            payload_root: app.payload_root.clone(),
            workspace_id: Some(workspace.to_owned()),
            app_id: Some(app.app_id.as_str().to_owned()),
            expected_package_hash: Some(original.package_hash.clone()),
            tilolang_connector: connector.map(str::to_owned),
            ..launcher::command::RunArgs::default()
        }
        .to_argv(),
    );
    // The person's grants for this app, in the file the launcher reads them
    // from: the same one a desktop session writes.
    let capabilities = launcher::capabilities::write_capability_file(
        &apps.root.join("tilo/capabilities"),
        app.app_id.as_str(),
        &apps.app_grants(app, workspace),
    )
    .map_err(|error| format!("refusing to launch {}: its grants: {error}", app.app_id))?;
    command
        .env("XDG_RUNTIME_DIR", &runtime_dir)
        .env(launcher::services::BLOB_SOCKET_ENV, sockets.content())
        // The launcher keeps the profile out of every grant it binds.
        .env(tilo_machine::DAEMON_PROFILE_VAR, &apps.root)
        // What the workspace trusts, as this device holds it: the launcher verifies the app's
        // publisher against it, and never asks this daemon's action listing, which answers only
        // once every workspace's providers do and so waits on launches like this one.
        .env(
            tilo_control::packages::WORKSPACE_TRUST_ENV,
            trust_reading(apps.package_trust(workspace)),
        )
        // The launcher connects every service itself; nothing inherited
        // from this process stands for one.
        .env_remove("TILO_SVC_COLLAB_FD")
        .env_remove("TILO_SVC_IDENTITY_FD")
        .env_remove("TILO_SVC_BLOBS_FD")
        .env_remove("TILO_RUNTIME_CONNECTION_OWNER_PID")
        .env_remove("TILO_RUNTIME_RESUME_LIVE")
        .stdin(Stdio::null());
    if !package_store::dev_env::DEV_ENV_OVERRIDES {
        for name in launcher::dev_env::DEV_OVERRIDE_VARS {
            command.env_remove(name);
        }
    }
    Ok((command, launcher, capabilities))
}

/// `trust` as the launcher reads a workspace's trust list ([`tilo_control::packages::trust`]).
pub(super) fn trust_reading(
    (attestors, revoked): crate::device::package_runs::PackageTrust,
) -> String {
    serde_json::json!({ "attestors": attestors, "revoked": revoked }).to_string()
}

/// The host session's Wayland socket, which the launcher binds into the
/// sandbox as the app's only display.
///
/// A daemon started before its login's compositor, as a session's own daemon is, reads the
/// display the login publishes for the programs beside the session
/// ([`tilo_paths::login::WAYLAND_DISPLAY_FILE`]), so a headless session's apps open on the
/// compositor it runs. A daemon a desktop starts already knows the display in its environment.
fn wayland_socket() -> Result<PathBuf, String> {
    let display = std::env::var_os("WAYLAND_DISPLAY")
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(published_display)
        .ok_or("refusing to launch: this session has no Wayland display")?;
    let socket = if display.is_absolute() {
        display
    } else {
        tilo_paths::xdg::runtime_dir()
            .ok_or("refusing to launch: the Wayland display has no runtime directory")?
            .join(display)
    };
    if !socket.exists() {
        return Err(format!(
            "refusing to launch: the Wayland display {} does not exist",
            socket.display()
        ));
    }
    Ok(socket)
}

/// The display name the session's compositor published to its login, if it published one.
fn published_display() -> Option<PathBuf> {
    let dir = tilo_paths::login::session_dir(std::env::var_os("XDG_RUNTIME_DIR"))?;
    let name = std::fs::read_to_string(dir.join(tilo_paths::login::WAYLAND_DISPLAY_FILE)).ok()?;
    let name = name.trim();
    (!name.is_empty()).then(|| PathBuf::from(name))
}

/// Prepare `<sockets>/launch/tilo/services` with the profile's collaboration and
/// identity sockets and the daemon's native endpoint under the names the
/// launcher looks for; the runtime directory to hand it.
///
/// The runtime directory is a private directory beside the daemon's service
/// sockets, never under the profile: a profile's path is the person's home and
/// state, which may be longer than a socket's address holds, while the sockets
/// already live where a socket fits.
fn service_directory(sockets: &Sockets) -> io::Result<PathBuf> {
    let services_dir = sockets.collab.parent().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "a service socket has no directory",
        )
    })?;
    let runtime_dir = services_dir.join(LAUNCH_RUNTIME_DIR);
    let services = runtime_dir.join("tilo/services");
    tilo_files::native::private::directory(&runtime_dir)?;
    tilo_files::native::private::directory(&runtime_dir.join("tilo"))?;
    tilo_files::native::private::directory(&services)?;
    for (name, target) in [
        (launcher::services::COLLAB_SERVICE, &sockets.collab),
        (launcher::services::IDENTITY_SERVICE, &sockets.identity),
        (launcher::services::NATIVE_SERVICE, &sockets.native),
    ] {
        let link = services.join(format!("{name}.sock"));
        if link.as_os_str().len() > MAX_SOCKET_PATH {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "the launcher's runtime path is too long for {}",
                    link.display()
                ),
            ));
        }
        link_service(target, &link)?;
    }
    Ok(runtime_dir)
}

/// Make `link` name `target`. The services are one set for the device, so two launches of an app
/// side by side ask for the same links: a link already there to `target` is the one this launch
/// needs.
///
/// The link is made under a name of its own and renamed into place. A rename replaces the name in
/// one step, so a launch that is checking the link never finds it missing while another launch
/// makes it, and two launches reaching the same link both end with one naming `target`. Removing
/// the old name first left exactly that window, and a launch that lost it refused a link the
/// other had already made.
fn link_service(target: &Path, link: &Path) -> io::Result<()> {
    if is_link_to(link, target) {
        return Ok(());
    }
    let staged = staged_link_name(link);
    std::os::unix::fs::symlink(target, &staged)?;
    match std::fs::rename(&staged, link) {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = std::fs::remove_file(&staged);
            // A name a link cannot take (a directory someone put there) is refused rather than
            // passed over: only a launch's own link may stand at it.
            Err(error)
        }
    }
}

/// A name beside `link` for the link this launch is about to rename into place: unique to the
/// launch, and no name a launch looks a service up by.
fn staged_link_name(link: &Path) -> PathBuf {
    static STAGED: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let name = link
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let staged = STAGED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    link.with_file_name(format!(".{name}.{}.{staged}", std::process::id()))
}

/// Whether `link` is a link to exactly `target`.
fn is_link_to(link: &Path, target: &Path) -> bool {
    std::fs::read_link(link).ok().as_deref() == Some(target)
}

/// The first launcher binary that exists.
///
/// # Errors
///
/// Refuses the launch when none does: there is no unconfined fallback.
pub(super) fn resolve_launcher(candidates: &[PathBuf]) -> Result<PathBuf, String> {
    candidates
        .iter()
        // On Tilo OS the old name beside a program in /usr/bin is a link to
        // `tilo`, not the launcher; the real one is in /usr/libexec/tilo.
        .find(|candidate| {
            candidate.is_file()
                && !(candidate.is_symlink()
                    && std::fs::canonicalize(candidate)
                        .ok()
                        .is_some_and(|target| target.file_name() != candidate.file_name()))
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "refusing to launch: tilo-launcher was not found (searched {}); Tilo never \
                 runs an app unsandboxed",
                candidates
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })
        .and_then(|launcher| {
            built_as_this_daemon(&launcher, launcher::BUILD)?;
            Ok(launcher)
        })
}

/// Whether the launcher at `path` was built from the launcher sources this daemon was
/// (`launcher_build`, [`launcher::BUILD`]): the two agree on its arguments and on the descriptors
/// handed to it only then, and a launcher from another build fails every start in a way no one can
/// read (an app's process that dies on an argument, a window link that breaks). Asked once for each
/// binary that stands at `path`. A script there stands in for the launcher where a test or a
/// developer put one: it is no build of Tilo's, and is not asked.
///
/// # Errors
/// Why the launcher is not this daemon's: it names another build, or none.
pub(super) fn built_as_this_daemon(path: &Path, launcher_build: &str) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt as _;
    use tilo_lock::MutexRecover as _;
    /// The build each launcher binary named (`None`: none), by where it stands and which file it is.
    type Named = std::collections::HashMap<(PathBuf, u64, u64, i64, i64), Option<String>>;
    static NAMED: std::sync::LazyLock<std::sync::Mutex<Named>> =
        std::sync::LazyLock::new(std::sync::Mutex::default);
    let meta = std::fs::metadata(path)
        .map_err(|error| format!("refusing to launch: {}: {error}", path.display()))?;
    let key = (
        path.to_owned(),
        meta.dev(),
        meta.ino(),
        meta.mtime(),
        meta.mtime_nsec(),
    );
    let known = NAMED.lock_recover().get(&key).cloned();
    let named = if let Some(named) = known {
        named
    } else {
        let mut magic = [0_u8; 4];
        let elf = std::fs::File::open(path)
            .and_then(|mut file| io::Read::read_exact(&mut file, &mut magic))
            .is_ok_and(|()| magic == *b"\x7fELF");
        if !elf {
            return Ok(());
        }
        let output = Command::new(path)
            .arg(launcher::BUILD_SUBCOMMAND)
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()
            .map_err(|error| {
                format!(
                    "refusing to launch: {} did not run: {error}",
                    path.display()
                )
            })?;
        let said = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        let named =
            (output.status.success() && !said.is_empty() && !said.contains(' ')).then_some(said);
        NAMED.lock_recover().insert(key, named.clone());
        named
    };
    if named.as_deref() == Some(launcher_build) {
        return Ok(());
    }
    let refusal = format!(
        "refusing to launch: {} is from another Tilo build than this daemon: it names {}, and \
         this daemon was built with the launcher sources {launcher_build}. Install the \
         tilo-launcher built with this tilo-runtime beside it",
        path.display(),
        named.map_or_else(
            || "no launcher build".to_owned(),
            |named| format!("the launcher sources {named}")
        ),
    );
    tracing::error!(%refusal, "the launcher beside this daemon is not its own");
    Err(refusal)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    tilo_test_env::scenario! {
        fn the_launcher_is_resolved_and_finds_the_profiles_services;

        phase the_launcher_finds_the_profiles_services_where_it_looks;
        {
            let temp = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(temp.path()).unwrap();
            let sockets = Sockets {
                collab: root.join("collab.sock"),
                identity: root.join("identity.sock"),
                blobs: root.join("blobs.sock"),
                native: root.join("native.sock"),
            };
            let _collab = std::os::unix::net::UnixListener::bind(&sockets.collab).unwrap();
            let _identity = std::os::unix::net::UnixListener::bind(&sockets.identity).unwrap();
            let _native = std::os::unix::net::UnixListener::bind(&sockets.native).unwrap();
            let runtime_dir = service_directory(&sockets).unwrap();
            assert_eq!(service_directory(&sockets).unwrap(), runtime_dir);
            assert_eq!(runtime_dir, root.join(LAUNCH_RUNTIME_DIR));
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set("XDG_RUNTIME_DIR", &runtime_dir);
            assert_eq!(
                launcher::services::collab_socket(),
                runtime_dir.join("tilo/services/collab.sock")
            );
            std::os::unix::net::UnixStream::connect(launcher::services::collab_socket()).unwrap();
            std::os::unix::net::UnixStream::connect(launcher::services::identity_socket()).unwrap();
            // The daemon's native endpoint, which the launcher connects for an app that names it.
            std::os::unix::net::UnixStream::connect(launcher::services::socket_for(
                launcher::services::NATIVE_SERVICE,
            ))
            .unwrap();
            let mode = std::fs::metadata(runtime_dir.join("tilo/services"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o077, 0);
        }

        phase a_launch_runtime_lives_beside_the_sockets_however_deep_the_profile;
        {
            // The person's profile is their home and state, which may be deeper than a socket's
            // address holds: the launcher's runtime directory is beside the daemon's sockets, so
            // the profile's depth never refuses a launch.
            let temp = tempfile::tempdir().unwrap();
            let base = std::fs::canonicalize(temp.path()).unwrap();
            let mut profile = base.join("home/.local/state/tilo/runtime");
            while profile
                .join("run/tilo/services/collab.sock")
                .as_os_str()
                .len()
                <= MAX_SOCKET_PATH
            {
                profile = profile.join("a-state-directory-named-long");
            }
            let sockets_dir = base.join("sockets");
            std::fs::create_dir(&sockets_dir).unwrap();
            let sockets = Sockets {
                collab: sockets_dir.join("collab.sock"),
                identity: sockets_dir.join("identity.sock"),
                blobs: sockets_dir.join("blobs.sock"),
                native: sockets_dir.join("native.sock"),
            };
            let runtime_dir = service_directory(&sockets).unwrap();
            assert_eq!(runtime_dir, sockets_dir.join(LAUNCH_RUNTIME_DIR));
            assert!(!runtime_dir.starts_with(&profile));
            for name in [
                launcher::services::COLLAB_SERVICE,
                launcher::services::IDENTITY_SERVICE,
                launcher::services::NATIVE_SERVICE,
            ] {
                let link = runtime_dir.join(format!("tilo/services/{name}.sock"));
                assert!(link.as_os_str().len() <= MAX_SOCKET_PATH, "{link:?}");
            }
        }

        phase a_runtime_that_does_not_fit_a_socket_is_refused_by_name;
        {
            let temp = tempfile::tempdir().unwrap();
            let mut dir = std::fs::canonicalize(temp.path()).unwrap();
            while dir
                .join(LAUNCH_RUNTIME_DIR)
                .join("tilo/services/collab.sock")
                .as_os_str()
                .len()
                <= MAX_SOCKET_PATH
            {
                dir = dir.join("a-directory-named-long");
            }
            let sockets = Sockets {
                collab: dir.join("collab.sock"),
                identity: dir.join("identity.sock"),
                blobs: dir.join("blobs.sock"),
                native: dir.join("native.sock"),
            };
            let error = service_directory(&sockets).unwrap_err();
            assert!(
                error.to_string().contains("too long for"),
                "{error}"
            );
        }

        phase a_link_another_launch_made_to_the_same_target_is_this_launches_link;
        {
            let temp = tempfile::tempdir().unwrap();
            let target = temp.path().join("collab.sock");
            std::fs::write(&target, b"").unwrap();
            let link = temp.path().join("services/collab.sock");
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            // Another launch made the link this one needs: the same target, taken as it is.
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert!(is_link_to(&link, &target));
            link_service(&target, &link).unwrap();
            assert_eq!(std::fs::read_link(&link).unwrap(), target);
            // An entry that is no link to the target is never one this launch made.
            let other = temp.path().join("other.sock");
            std::fs::write(&other, b"").unwrap();
            std::fs::remove_file(&link).unwrap();
            std::os::unix::fs::symlink(&other, &link).unwrap();
            assert!(!is_link_to(&link, &target));
            let plain = temp.path().join("plain");
            std::fs::write(&plain, b"").unwrap();
            assert!(!is_link_to(&plain, &target));
            let directory = temp.path().join("directory");
            std::fs::create_dir(&directory).unwrap();
            assert!(!is_link_to(&directory, &target));
            assert!(!is_link_to(&temp.path().join("missing"), &target));
            // A stale link is replaced by the one this launch needs.
            link_service(&target, &link).unwrap();
            assert_eq!(std::fs::read_link(&link).unwrap(), target);
            // An entry that cannot be a link refuses the launch rather than passing it on.
            let refusal = temp.path().join("refusal/collab.sock");
            std::fs::create_dir_all(refusal.parent().unwrap()).unwrap();
            std::fs::create_dir(&refusal).unwrap();
            assert!(link_service(&target, &refusal).is_err());
        }

        phase launches_side_by_side_share_the_services_they_made;
        {
            // Two situations of one app start side by side, so each launch makes the same links:
            // the ones that lose the race find the link another made instead of failing.
            let temp = tempfile::tempdir().unwrap();
            let root = std::fs::canonicalize(temp.path()).unwrap();
            let sockets = Sockets {
                collab: root.join("collab.sock"),
                identity: root.join("identity.sock"),
                blobs: root.join("blobs.sock"),
                native: root.join("native.sock"),
            };
            let _collab = std::os::unix::net::UnixListener::bind(&sockets.collab).unwrap();
            let _identity = std::os::unix::net::UnixListener::bind(&sockets.identity).unwrap();
            let _native = std::os::unix::net::UnixListener::bind(&sockets.native).unwrap();
            let together = std::sync::Barrier::new(4);
            std::thread::scope(|scope| {
                for _ in 0..4 {
                    scope.spawn(|| {
                        for _ in 0..50 {
                            together.wait();
                            service_directory(&sockets).expect("a launch finds the services");
                        }
                    });
                }
            });
            let services = root.join(LAUNCH_RUNTIME_DIR).join("tilo/services");
            for (name, target) in [
                (launcher::services::COLLAB_SERVICE, &sockets.collab),
                (launcher::services::IDENTITY_SERVICE, &sockets.identity),
                (launcher::services::NATIVE_SERVICE, &sockets.native),
            ] {
                let link = services.join(format!("{name}.sock"));
                assert_eq!(&std::fs::read_link(&link).unwrap(), target);
            }
        }

        phase a_link_a_launch_replaces_is_never_missing;
        {
            // A launch that finds a stale link replaces it. The replacement is one step, so a
            // launch looking the link up while another replaces it never finds the name gone:
            // removing the old name first left it missing, and a launch that looked then refused
            // a link another had already made.
            use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
            let temp = tempfile::tempdir().unwrap();
            let target = temp.path().join("collab.sock");
            std::fs::write(&target, b"").unwrap();
            let stale = temp.path().join("stale.sock");
            std::fs::write(&stale, b"").unwrap();
            let link = temp.path().join("services/collab.sock");
            std::fs::create_dir_all(link.parent().unwrap()).unwrap();
            let mut missing = 0;
            for _ in 0..300 {
                let _ = std::fs::remove_file(&link);
                std::os::unix::fs::symlink(&stale, &link).unwrap();
                let replacements = AtomicUsize::new(0);
                let stop = AtomicBool::new(false);
                std::thread::scope(|scope| {
                    for _ in 0..3 {
                        scope.spawn(|| {
                            link_service(&target, &link).expect("a launch replaces the link");
                            if replacements.fetch_add(1, Ordering::Relaxed) == 2 {
                                stop.store(true, Ordering::Relaxed);
                            }
                        });
                    }
                    // The name is a link at every instant, whatever a launch is making of it.
                    let mut reads = 0_u32;
                    while !stop.load(Ordering::Relaxed) || reads < 50 {
                        if std::fs::read_link(&link).is_err() {
                            missing += 1;
                        }
                        reads = reads.saturating_add(1);
                    }
                });
                assert_eq!(
                    std::fs::read_link(&link).unwrap(),
                    target,
                    "the launch's link stands after its replacement"
                );
            }
            assert_eq!(missing, 0, "the link was missing {missing} times");
        }

        phase no_launcher_binary_refuses_rather_than_running_unconfined;
        {
            let temp = tempfile::tempdir().unwrap();
            let missing = vec![temp.path().join("nowhere/tilo-launcher")];
            let err = resolve_launcher(&missing).unwrap_err();
            assert!(err.contains("refusing to launch"), "{err}");
            assert!(err.contains("nowhere/tilo-launcher"), "{err}");
            // A directory of that name is not a launcher either.
            std::fs::create_dir_all(&missing[0]).unwrap();
            assert!(resolve_launcher(&missing).is_err());
        }

        phase a_launcher_from_another_build_is_refused_before_any_start;
        {
            // Programs that answer `build` as a launcher would: `echo` names the build "build",
            // `false` names none, as a launcher from before builds were named fails the argument.
            let temp = tempfile::tempdir().unwrap();
            let program = |name: &str| {
                let path = temp.path().join(name);
                std::os::unix::fs::symlink(format!("/usr/bin/{name}"), &path).unwrap();
                path
            };
            let (echo, falls) = (program("echo"), program("false"));
            built_as_this_daemon(&echo, "build").expect("a launcher of this build runs");
            let err = built_as_this_daemon(&echo, "0123abcd").unwrap_err();
            assert!(err.contains("another Tilo build"), "{err}");
            assert!(err.contains("sources build") && err.contains("0123abcd"), "{err}");
            let err = built_as_this_daemon(&falls, "0123abcd").unwrap_err();
            assert!(err.contains("no launcher build"), "{err}");
            // A script stands in for a launcher in a test, and is no build to ask.
            let script =
                tilo_test_env::script(temp.path().join("script"), "#!/bin/sh\nexit 1\n").unwrap();
            built_as_this_daemon(script.path(), "0123abcd").expect("a stand-in is not asked");
        }
    }

    /// A login publishes the display its session's compositor listens on; a daemon started
    /// before it reads that, so a headless session's apps open on the compositor it runs.
    #[test]
    fn a_daemon_reads_the_display_its_login_published() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = std::fs::canonicalize(dir.path()).unwrap();
        let login = tilo_paths::login::session_dir(Some(runtime.clone().into_os_string())).unwrap();
        std::fs::create_dir_all(&login).unwrap();
        std::fs::write(
            login.join(tilo_paths::login::WAYLAND_DISPLAY_FILE),
            "wayland-0\n",
        )
        .unwrap();
        std::fs::write(runtime.join("wayland-0"), b"").unwrap();
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment.set("XDG_RUNTIME_DIR", &runtime);
        environment.remove("WAYLAND_DISPLAY");
        assert_eq!(wayland_socket().unwrap(), runtime.join("wayland-0"));
    }

    #[test]
    fn a_launch_with_no_display_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let runtime = std::fs::canonicalize(dir.path()).unwrap();
        let mut environment = tilo_test_env::ScopedEnv::new();
        environment.set("XDG_RUNTIME_DIR", &runtime);
        environment.remove("WAYLAND_DISPLAY");
        assert!(wayland_socket().is_err());
    }
}
