//! The launch kind "tilolang host": one process per workspace and author that runs that
//! author's tilolang apps in that workspace, each as an instance
//! (`docs/designs/app-language/app-window.md`).
//!
//! It is no app launch. The same sandbox and binary run the window a device shows on a web page
//! ([`runtime_portal::process_link::PAGE_ENV`]), which answers the page's link and draws nothing;
//! that window is opened for an app, so it runs in the app's own sandbox, while a host keeps the
//! default one.

use super::{
    LaunchError, LaunchOptions, compile_app_baseline, find_linked_runtimes, stage_seccomp_blob,
};
use std::os::fd::{AsRawFd as _, OwnedFd, RawFd};
use std::path::Path;
use std::process::Command;

use crate::manifest::TILOLANG_BIN as BIN;
use crate::seccomp::SeccompProfile;

/// The subcommand the session starts a tilolang host with.
pub const SUBCOMMAND: &str = "tilolang-process";

/// Where the host sees its storage.
pub const STORAGE_MOUNT: &str = "/run/tilolang-process/storage";

/// The flag naming the storage a launch the device's app host started keeps in this account's
/// own data, `<workspace>/<name>` ([`own_storage`]).
pub const OWN_STORAGE_FLAG: &str = "--own-storage";

/// The workspace part of a spare's storage: a spare runs no app of any workspace, and keeps
/// storage of its own until the start that takes it ends ([`forget_spare_storage`]).
pub const SPARE_STORAGE: &str = ".spares";

/// Where the storage `named` (`<workspace>/<name>`) is in the data of the account this launcher
/// runs as.
fn own_storage_dir(named: &str) -> std::io::Result<std::path::PathBuf> {
    let plain =
        |part: &str| !part.is_empty() && part != "." && part != ".." && !part.contains(['/', '\0']);
    let Some((workspace, name)) = named
        .split_once('/')
        .filter(|(workspace, name)| plain(workspace) && plain(name))
    else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{named:?} is not a workspace and a name"),
        ));
    };
    let data = tilo_paths::xdg::data_home().ok_or_else(|| {
        std::io::Error::new(
            std::io::ErrorKind::NotFound,
            "this account has no data directory: neither XDG_DATA_HOME nor HOME is set",
        )
    })?;
    Ok(data
        .join("tilo")
        .join("tilolang-processes")
        .join(workspace)
        .join(name))
}

/// The storage `named` (`<workspace>/<name>`) in the data of the account this launcher runs as,
/// made if it is not there yet and opened as the directory the host is handed.
///
/// The device's app host starts a process as an account of its own, which can neither write to
/// nor reach a directory of the daemon's: bwrap mounts a directory only by a path it resolves,
/// one handed over as a descriptor too. So what such a process keeps is that account's own.
///
/// # Errors
/// A name that is not two plain path components, no data directory, or one that cannot be made.
pub fn own_storage(named: &str) -> std::io::Result<OwnedFd> {
    let dir = own_storage_dir(named)?;
    make_storage_dir(&dir)?;
    let opened = std::fs::File::open(&dir)?;
    if !opened.metadata()?.is_dir() {
        return Err(std::io::Error::other(format!(
            "{} is no directory",
            dir.display()
        )));
    }
    Ok(OwnedFd::from(opened))
}

/// Remove the storage `named` once its host ended, when it is a spare's ([`SPARE_STORAGE`]): the
/// daemon that started the spare cannot reach this account's data, and no later start is handed
/// that storage again.
///
/// # Errors
/// A spare's storage that is there and cannot be removed.
pub fn forget_spare_storage(named: &str) -> std::io::Result<()> {
    if named.split_once('/').map(|(workspace, _)| workspace) != Some(SPARE_STORAGE) {
        return Ok(());
    }
    remove_spare_storage_dir(&own_storage_dir(named)?)
}

/// Make the storage directory `dir`, with the directories that hold it, private to this
/// account. A spare's storage stands in the directory of the spares, which the last spare to end
/// removes ([`remove_spare_storage_dir`]): one that went as this was made is made again.
///
/// # Errors
/// The directory cannot be made.
pub fn make_storage_dir(dir: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::DirBuilderExt as _;
    let create = || {
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)
    };
    for _ in 0..3 {
        match create() {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            made => return made,
        }
    }
    create()
}

/// Remove `dir`, the storage of a spare that ended, and the directory of the spares
/// ([`SPARE_STORAGE`]) with it once no other spare keeps storage there: no empty directory of a
/// process that is gone is left behind.
///
/// # Errors
/// Either is there and cannot be removed.
pub fn remove_spare_storage_dir(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(error),
        _ => {}
    }
    let Some(spares) = dir.parent() else {
        return Ok(());
    };
    match std::fs::remove_dir(spares) {
        Err(error)
            if !matches!(
                error.kind(),
                std::io::ErrorKind::NotFound | std::io::ErrorKind::DirectoryNotEmpty
            ) =>
        {
            Err(error)
        }
        _ => Ok(()),
    }
}

/// The network a tilolang process holds: a page window opened for an app reaches the network
/// that app was granted when its egress is unrestricted (a filtered allowlist is not proxied
/// here, and reaches none); a host or a spare reaches none.
fn network_grant(sandbox: Option<(SeccompProfile, bool)>) -> crate::profile::NetworkGrant {
    match sandbox {
        Some((_, true)) => crate::profile::NetworkGrant::HOST,
        Some((_, false)) | None => crate::profile::NetworkGrant::NONE,
    }
}

/// The Landlock rules a process reads by: an app window's read profile and the `/proc` rule its
/// engine's own user namespace needs, with the public trust store only for a network grant — an
/// unnamed bind returns EACCES on every open.
fn push_read_rules(argv: &mut Vec<String>, sandbox: Option<(SeccompProfile, bool)>) {
    for path in crate::profile::landlock_ro_paths(network_grant(sandbox)) {
        argv.extend(["--ro".to_owned(), path.display().to_string()]);
    }
    if let Some((profile, _)) = sandbox {
        for path in crate::profile::landlock_rw_nested_sandbox_paths(profile) {
            argv.extend(["--rw".to_owned(), path.display().to_string()]);
        }
    }
}

/// The zone database and the device's zone, which the host's clock reads the person's day by.
pub const ZONE_PATHS: [&str; 2] = ["/usr/share/zoneinfo", "/etc/localtime"];

/// The seccomp filters' descriptors in the sandbox's setup.
const CLONE3_COMPAT_FD: RawFd = crate::services::CLONE3_COMPAT_SECCOMP_CHILD_FD;
const BASELINE_FD: RawFd = crate::services::BASELINE_SECCOMP_CHILD_FD;

/// What a tilolang process is started with.
#[derive(Clone, Debug)]
pub struct ProcessLaunch {
    /// The tilolang runtime, `tilolang/<version>`.
    pub runtime: String,
    /// The Tilo runtime the process's binary runs on, `tilo-runtime/<version>`.
    pub app_runtime: String,
    /// The app a page window is opened for: a window that shows a page runs in the app's own
    /// sandbox. `None` for a host, which runs the app's code and stays in the default one.
    pub app: Option<super::AppSandbox>,
}

/// The app's home in its sandbox: the storage it is handed, as a native app's is the directory it
/// is bound. A file a person names with `~/`, and what a library keeps under it, is the app's own,
/// and never a directory the sandbox cannot reach.
fn push_home(argv: &mut Vec<String>) {
    argv.extend([
        "--setenv".to_owned(),
        "HOME".to_owned(),
        STORAGE_MOUNT.to_owned(),
    ]);
}

/// The bubblewrap arguments of a process on the verified tilolang runtime bundle `runtime_root` of
/// `version`, running on the verified Tilo runtime `app_runtime` (its root and version), holding
/// `storage` — the directory fd it takes its storage open on, which sandbox setup mounts at
/// [`STORAGE_MOUNT`] — with the launcher's own binary at `shim` for Landlock. A `page` window runs
/// on its patch connection and its page link instead of a process link, in `sandbox` when it is
/// opened for an app.
#[must_use]
pub fn bwrap_argv(
    (runtime_root, version): (&Path, &str),
    app_runtime: (&Path, &str),
    storage: RawFd,
    shim: &Path,
    page: bool,
    sandbox: Option<(SeccompProfile, bool)>,
) -> Vec<String> {
    use runtime_portal::process_link::{CHILD_FD, FD_ENV, PAGE_ENV, PAGE_FD};
    let runtime_mount = crate::sandbox::runtime_mount_for(version);
    let mut argv: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    // The app host's systemd unit masks kernel controls in /proc. Linux
    // refuses a new procfs mount from that view. Ordinary hosts have no
    // procfs grant and use the descriptors handed to them directly.
    if sandbox.is_some_and(|(profile, _)| profile.allows_nested_sandbox()) {
        argv.extend(["--proc", "/proc"].map(str::to_owned));
    }
    // A page window opened for an app reaches the network the app declares, as the app's own
    // launch does; a host and a spare reach none.
    if let Some((_, true)) = sandbox {
        argv.push("--share-net".to_owned());
    }
    argv.push("--clearenv".to_owned());
    let (descriptors, descriptors_named) = if page {
        (PAGE_ENV, format!("{CHILD_FD},{PAGE_FD}"))
    } else {
        (FD_ENV, CHILD_FD.to_string())
    };
    for (name, value) in [
        ("PATH", crate::sandbox::SANDBOX_PATH.to_owned()),
        (descriptors, descriptors_named),
        (
            runtime_portal::process_link::STORAGE_ENV,
            STORAGE_MOUNT.to_owned(),
        ),
    ] {
        argv.extend(["--setenv".to_owned(), name.to_owned(), value]);
    }
    // The app's home is the storage it is handed, as a native app's is the directory it is bound:
    // a file a person names with `~/`, and what a library keeps under it, is the app's own, and
    // never a directory the sandbox cannot reach.
    push_home(&mut argv);
    // The person's language and zone, as an app inherits them: `today` an instance writes and filters
    // by is the day their window heads its rows by.
    for &name in crate::sandbox::INHERITED_ENV {
        if let Some(value) = std::env::var_os(name).filter(|value| !value.is_empty()) {
            argv.extend([
                "--setenv".to_owned(),
                name.to_owned(),
                value.to_string_lossy().into_owned(),
            ]);
        }
    }
    // The Tilo runtime: the loader, `LD_LIBRARY_PATH` and libraries, as for an app; the tilolang
    // bundle beside it, as an app's entrypoint runtime is.
    crate::sandbox::push_runtime_bundle(&mut argv, Some(app_runtime));
    let _ = crate::sandbox::push_required_runtime(&mut argv, runtime_root, version);
    // A page window opened for an app reads the system profile the app's own launch reads, the
    // public trust store with it only when that app's network grant reaches the host's network.
    if sandbox.is_some() {
        crate::profile::push_system_profile(&mut argv, network_grant(sandbox));
    }
    for zone in ZONE_PATHS {
        argv.extend(["--ro-bind-try", zone, zone].map(str::to_owned));
    }
    argv.extend([
        "--bind-fd".to_owned(),
        storage.to_string(),
        STORAGE_MOUNT.to_owned(),
    ]);
    // The machine code the device's daemon compiled for the modules this host runs, read-only.
    crate::sandbox::push_compiled_modules(&mut argv);
    // The staged theme bundles, so an instance this host draws in its own process wears the
    // applied theme.
    crate::sandbox::push_theme_bundles(&mut argv);
    // Landlock inside the namespace, through the launcher's own binary: read and execute the runtime,
    // write the storage, no TCP; every descriptor but the socket closed.
    argv.extend([
        "--ro-bind".to_owned(),
        shim.display().to_string(),
        super::SHIM_MOUNT_PATH.to_owned(),
        super::SHIM_MOUNT_PATH.to_owned(),
        crate::landlock_shim::SANDBOX_EXEC_SUBCOMMAND.to_owned(),
        "--ro".to_owned(),
        runtime_mount.display().to_string(),
    ]);
    super::push_runtime_landlock_rules(&mut argv, Some(app_runtime));
    // The app's read profile and the `/proc` rule its engine's own user namespace needs, exactly
    // as the app's launch carries them; a host's default sandbox reads what the binds above gave.
    push_read_rules(&mut argv, sandbox);
    // The staged theme bundles and the compiled painter sets the instance's theme is read from.
    crate::sandbox::push_theme_bundles_landlock(&mut argv);
    for zone in ZONE_PATHS {
        argv.extend(["--ro-noexec", zone].map(str::to_owned));
    }
    argv.extend([
        "--rw-noexec".to_owned(),
        STORAGE_MOUNT.to_owned(),
        "--keep-fd".to_owned(),
        CHILD_FD.to_string(),
    ]);
    if !matches!(sandbox, Some((_, true))) {
        argv.push("--net-restricted".to_owned());
    }
    if page {
        argv.extend(["--keep-fd".to_owned(), PAGE_FD.to_string()]);
    }
    argv.extend([
        "--".to_owned(),
        runtime_mount.join(BIN).display().to_string(),
    ]);
    argv
}

/// What the session hands a tilolang host for one instance of an installed tilolang app, read from the
/// installation verified as a launch of it verifies it.
#[derive(Debug)]
pub struct VerifiedInstance {
    /// The tilolang runtime its code runs on, `tilolang/<version>`: its entrypoint's, or the one
    /// the package requires beside a program's runtime.
    pub runtime: String,
    /// The Tilo runtime it names, `tilo-runtime/<version>`.
    pub app_runtime: String,
    /// The identity of the publisher whose key signed the package: the author whose host runs it.
    pub publisher: [u8; 32],
    /// Its module, from the verified payload, with the standard library of its tilolang runtime
    /// when that runtime is installed here.
    pub module: runtime_portal::process_link::Module,
}

impl VerifiedInstance {
    /// Whether both runtimes it names are installed here, so a host on them can start: an app installed
    /// for runtimes since replaced runs nowhere until it is built again.
    #[must_use]
    pub fn runs_here(&self) -> bool {
        super::runtime_installed(&self.runtime) && super::runtime_installed(&self.app_runtime)
    }
}

/// The tilolang app `installed`, installed at `manifest_path` with its payload at `payload_root`, whose
/// signed root hashes to `expected`: verified (its files, its signature, its publisher not in
/// `revoked`, the keys the workspace it runs in refuses) and read for a tilolang host.
pub fn verified_instance(
    installed: &package_store::InstalledPackage,
    manifest_path: &Path,
    payload_root: &Path,
    expected: &str,
    revoked: &tilo_app_package::RevocationList,
) -> Result<VerifiedInstance, LaunchError> {
    let (manifest, publisher) = super::verified_launch_publisher_against(
        installed,
        manifest_path,
        payload_root,
        expected,
        revoked,
    )?;
    let not_tilolang =
        || LaunchError::InvalidServiceLaunch(format!("{} is no tilolang app", manifest.package_id));
    let runtime = crate::manifest::code_runtime(&manifest, payload_root)
        .map(str::to_owned)
        .ok_or_else(not_tilolang)?;
    let app_runtime = manifest.runtime.clone().ok_or_else(not_tilolang)?;
    let mut module = runtime_portal::process_link::Module::read(payload_root)?;
    // The standard library is the runtime's, never the package's: a runtime that is not
    // installed here leaves the module without it, and the instance does not run here
    // ([`VerifiedInstance::runs_here`]).
    if let Some(std) = super::runtime_std(&runtime)? {
        module = module.with_std(std);
    }
    Ok(VerifiedInstance {
        runtime,
        app_runtime,
        publisher,
        module,
    })
}

/// Start the tilolang host `launch` on `socket`, keeping `storage`, and wait for it to end; or,
/// handed a `page` window's patch connection and page link, that window, while this process keeps
/// `socket`.
pub fn launch_tilolang_process(
    launch: &ProcessLaunch,
    socket: OwnedFd,
    storage: OwnedFd,
    page: Option<&(OwnedFd, OwnedFd)>,
    opts: &LaunchOptions,
) -> Result<std::process::ExitStatus, LaunchError> {
    let ((runtime_root, version), (app_root, app_version)) =
        find_linked_runtimes(SUBCOMMAND, &launch.runtime, &launch.app_runtime, opts)?;
    if !runtime_root.join(BIN).is_file() {
        return Err(LaunchError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("the runtime {} has no {BIN}", launch.runtime),
        )));
    }
    let mode = rustix::fs::fstat(&storage)
        .map_err(std::io::Error::from)?
        .st_mode;
    if !rustix::fs::FileType::from_raw_mode(mode).is_dir() {
        return Err(LaunchError::Io(std::io::Error::new(
            std::io::ErrorKind::NotADirectory,
            "the host's storage is no directory",
        )));
    }
    let shim = match &opts.sandbox_shim_bin {
        Some(shim) => shim.clone(),
        None => std::env::current_exe()?,
    };
    // A page window opened for an app runs in that app's sandbox: the manifest is read here, as
    // the app's own launch reads it, and the profile, the `/proc` rule and the network come from
    // it. A host and a spare hold no app, so they keep the default profile and no network.
    let (sandbox, app_seccomp) = match (page.is_some(), &launch.app) {
        (true, Some(app)) => {
            let manifest = crate::manifest::read_manifest(&app.manifest)?;
            let capabilities = super::resolve_capabilities(&manifest, opts);
            let egress =
                crate::egress_proxy::egress_decision(&manifest, &capabilities, &app.payload_root);
            if matches!(egress, crate::egress_proxy::EgressDecision::Filtered(_)) {
                tracing::warn!(
                    app = %manifest.package_id,
                    "a page window's allowlisted network is not proxied: it reaches no network"
                );
            }
            let profile = crate::seccomp::manifest_profile(&manifest.sandbox, &manifest.package_id);
            let seccomp =
                super::stage_seccomp(&manifest, crate::seccomp::SyscallGrants::default())?;
            (Some((profile, egress.shares_host_network())), Some(seccomp))
        }
        _ => (None, None),
    };
    let (clone3, baseline) = match app_seccomp {
        Some(seccomp) => (seccomp.clone3_compat, seccomp.baseline),
        None => (
            stage_seccomp_blob(&crate::seccomp::compile_clone3_compat()?)?,
            stage_seccomp_blob(&compile_app_baseline(
                SeccompProfile::default(),
                crate::seccomp::SyscallGrants::default(),
            )?)?,
        ),
    };
    let mut argv = vec![
        "--add-seccomp-fd".to_owned(),
        CLONE3_COMPAT_FD.to_string(),
        "--add-seccomp-fd".to_owned(),
        BASELINE_FD.to_string(),
    ];
    argv.extend(bwrap_argv(
        (&runtime_root, &version),
        (&app_root, &app_version),
        runtime_portal::process_link::STORAGE_FD,
        &shim,
        page.is_some(),
        sandbox,
    ));
    let mut command = Command::new(opts.bwrap_bin.clone().unwrap_or_else(|| "bwrap".into()));
    command
        .args(&argv)
        .env_clear()
        .stdin(std::process::Stdio::null());
    // A page window holds its two connections; the link it was started on stays with this
    // process, which ends with the window. The storage rides as a directory fd, never a path: a
    // host that runs as an account of its own could not reach one.
    let (link, page) = match page {
        Some((patch, page)) => (patch.as_raw_fd(), Some(page.as_raw_fd())),
        None => (socket.as_raw_fd(), None),
    };
    let mut placed = vec![
        (link, runtime_portal::process_link::CHILD_FD),
        (
            storage.as_raw_fd(),
            runtime_portal::process_link::STORAGE_FD,
        ),
        (clone3.as_raw_fd(), CLONE3_COMPAT_FD),
        (baseline.as_raw_fd(), BASELINE_FD),
    ];
    placed.extend(page.map(|page| (page, runtime_portal::process_link::PAGE_FD)));
    crate::inherit::hand_down(&mut command, placed, false);
    let status = command.status()?;
    drop((socket, storage, clone3, baseline));
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(argv: &[String], flag: &str) -> Vec<(String, String)> {
        argv.windows(3)
            .filter(|window| window[0] == flag)
            .map(|window| (window[1].clone(), window[2].clone()))
            .collect()
    }

    /// A spare's storage goes when it ends, and the directory of the spares goes with the last
    /// one: no empty directory of a process that is gone stays behind, and a spare started after
    /// it makes it again.
    #[test]
    fn the_last_spare_to_end_leaves_no_directory_of_the_spares() {
        let data = tempfile::tempdir().unwrap();
        let spares = data.path().join(SPARE_STORAGE);
        let (first, second) = (spares.join("first"), spares.join("second"));
        make_storage_dir(&first).unwrap();
        make_storage_dir(&second).unwrap();
        std::fs::write(first.join("kept"), b"an instance's").unwrap();
        remove_spare_storage_dir(&first).unwrap();
        assert!(
            !first.exists() && second.is_dir(),
            "the other spare's storage stays"
        );
        remove_spare_storage_dir(&second).unwrap();
        assert!(
            !spares.exists(),
            "the last spare to end takes the directory of the spares"
        );
        remove_spare_storage_dir(&second).expect("storage already gone is no failure");
        make_storage_dir(&first).unwrap();
        assert!(first.is_dir(), "a later spare makes it again");
    }

    tilo_test_env::scenario! {
        fn a_tilolang_process_runs_installed_runtimes_and_holds_only_its_own;

        phase an_instance_runs_here_only_on_runtimes_that_are_installed;
        // An instance runs here only while both runtimes it names are installed: once a newer build
        // replaced one, the app is no candidate for a host.
        {
            let root = tempfile::tempdir().unwrap();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.set(runtime_bundle::RUNTIME_DIR_ENV, root.path());
            let baked = "2026.07+native.b16b0fa4317d8b7d24aa5b3569d44fa9";
            for version in [baked, "0.1.0+tilolang"] {
                let dir = root.path().join(version);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(runtime_bundle::BUNDLE_MANIFEST_FILENAME), "").unwrap();
            }
            let instance = |app_runtime: &str| VerifiedInstance {
                runtime: "tilolang/0.1.0+tilolang".to_owned(),
                app_runtime: app_runtime.to_owned(),
                publisher: [0; 32],
                module: runtime_portal::process_link::Module::default(),
            };
            assert!(instance(&format!("tilo-runtime/{baked}")).runs_here());
            assert!(
                !instance("tilo-runtime/2026.07+native.4c4a00000000000000000000000000ff").runs_here(),
                "the runtime an earlier build named, since replaced"
            );
            let mut on_gone_tilolang = instance(&format!("tilo-runtime/{baked}"));
            on_gone_tilolang.runtime = "tilolang/0.0.9+tilolang".to_owned();
            assert!(!on_gone_tilolang.runs_here());
        }

        phase a_tilolang_process_holds_its_runtime_its_storage_and_its_socket_only;
        // The host holds the runtime read-only, its storage, its socket, and nothing an app would: no
        // display, no bus, no service, no network, no home, no app storage.
        {
            let mut zone = tilo_test_env::ScopedEnv::new();
            zone.set("TZ", "America/Los_Angeles");
            let argv = bwrap_argv(
                (
                    Path::new("/usr/lib/tilo/runtimes/tilolang/0.1.0"),
                    "0.1.0+tilolang",
                ),
                (
                    Path::new("/usr/lib/tilo/runtimes/tilo/2026.10.1"),
                    "2026.10.1",
                ),
                runtime_portal::process_link::STORAGE_FD,
                Path::new("/usr/libexec/tilo-launcher"),
                false,
                None,
            );
            assert!(
                argv.contains(&"--unshare-all".to_owned()),
                "no network, no ipc"
            );
            assert!(argv.contains(&"--clearenv".to_owned()));
            assert!(!argv.iter().any(|arg| arg == "--proc" || arg == "/proc"));
            // Its storage goes over as the directory fd the daemon opened, never as a path the
            // host could not reach.
            let storage = pair(&argv, "--bind-fd");
            assert_eq!(
                storage,
                [(
                    runtime_portal::process_link::STORAGE_FD.to_string(),
                    STORAGE_MOUNT.to_owned()
                )],
                "its storage is the one thing it writes"
            );
            assert!(pair(&argv, "--bind").is_empty(), "{argv:?}");
            let mounted: Vec<String> = pair(&argv, "--ro-bind")
                .into_iter()
                .map(|(_, to)| to)
                .collect();
            assert!(mounted.contains(&"/run/tilo-runtime/0.1.0+tilolang".to_owned()));
            assert!(
                mounted.contains(&"/run/tilo-runtime/2026.10.1".to_owned()),
                "the Tilo runtime its binary runs on"
            );
            for forbidden in ["wayland", "dbus", "bus", "/home", "tilo-svc", "/run/user"] {
                assert!(
                    !mounted.iter().any(|to| to.contains(forbidden)),
                    "{forbidden} is not in a host's sandbox: {mounted:?}"
                );
            }
            let read_only = pair(&argv, "--ro-bind-try");
            for zone in ZONE_PATHS {
                assert!(
                    read_only.contains(&(zone.to_owned(), zone.to_owned())),
                    "the person's zone is read where an app reads it: {read_only:?}"
                );
            }
            let env = pair(&argv, "--setenv");
            assert!(
                env.contains(&("TZ".to_owned(), "America/Los_Angeles".to_owned())),
                "the zone the person chose for the session: {env:?}"
            );
            assert!(env.contains(&(
                runtime_portal::process_link::FD_ENV.to_owned(),
                runtime_portal::process_link::CHILD_FD.to_string()
            )));
            assert!(
                !env.iter().any(|(name, _)| name.starts_with("TILO_SVC_")
                    && name != runtime_portal::process_link::FD_ENV
                    || name == "WAYLAND_DISPLAY"
                    || name == "TILO_WORKSPACE_ID"),
                "no service, display or app identity: {env:?}"
            );
            let shim = argv
                .iter()
                .position(|arg| arg == crate::landlock_shim::SANDBOX_EXEC_SUBCOMMAND)
                .expect("Landlock is applied");
            let rest = &argv[shim..];
            // A host holds no network grant: it reads none of the public trust store.
            for path in crate::profile::TLS_TRUST_PATHS {
                assert!(
                    !read_only.iter().any(|(_, to)| to == path),
                    "{path} is bound to a host that reaches no network: {argv:?}"
                );
                assert!(
                    !rest.windows(2)
                        .any(|window| window[0] == "--ro" && window[1] == *path),
                    "{path} is granted to a host that reaches no network: {argv:?}"
                );
            }
            assert!(rest.contains(&"--net-restricted".to_owned()));
            assert_eq!(
                rest.windows(2)
                    .filter(|w| w[0] == "--keep-fd")
                    .map(|w| w[1].clone())
                    .collect::<Vec<_>>(),
                [runtime_portal::process_link::CHILD_FD.to_string()],
                "only the socket is kept"
            );
            assert_eq!(
                rest.windows(2)
                    .filter(|w| w[0] == "--rw" || w[0] == "--rw-noexec")
                    .map(|w| w[1].clone())
                    .collect::<Vec<_>>(),
                [STORAGE_MOUNT],
                "it writes only its storage, and runs nothing from it"
            );
            assert_eq!(
                argv.last().map(String::as_str),
                Some("/run/tilo-runtime/0.1.0+tilolang/bin/tilolang-process")
            );

            // A page window: the same sandbox, holding its patch connection and its page link in
            // place of a process link, and running the same binary.
            let window = bwrap_argv(
                (
                    Path::new("/usr/lib/tilo/runtimes/tilolang/0.1.0"),
                    "0.1.0+tilolang",
                ),
                (
                    Path::new("/usr/lib/tilo/runtimes/tilo/2026.10.1"),
                    "2026.10.1",
                ),
                runtime_portal::process_link::STORAGE_FD,
                Path::new("/usr/libexec/tilo-launcher"),
                true,
                None,
            );
            let env = pair(&window, "--setenv");
            assert!(env.contains(&(
                runtime_portal::process_link::PAGE_ENV.to_owned(),
                "36,37".to_owned()
            )));
            assert!(
                !env.iter()
                    .any(|(name, _)| name == runtime_portal::process_link::FD_ENV),
                "a page window has no process link: {env:?}"
            );
            assert_eq!(
                window
                    .windows(2)
                    .filter(|w| w[0] == "--keep-fd")
                    .map(|w| w[1].clone())
                    .collect::<Vec<_>>(),
                ["36", "37"]
            );
            assert_eq!(
                pair(&window, "--bind-fd"),
                [(
                    runtime_portal::process_link::STORAGE_FD.to_string(),
                    STORAGE_MOUNT.to_owned()
                )]
            );
            assert_eq!(
                window.last().map(String::as_str),
                Some("/run/tilo-runtime/0.1.0+tilolang/bin/tilolang-process")
            );
            assert!(
                window.contains(&"--net-restricted".to_owned()),
                "a page window of no app reaches no network"
            );

            // A page window opened for an app that declares the web engine's sandbox runs in it:
            // the host network is shared, the engine's id maps are writable under `/proc`, and the
            // system profile the app's own launch reads is bound.
            let app_window = bwrap_argv(
                (
                    Path::new("/usr/lib/tilo/runtimes/tilolang/0.1.0"),
                    "0.1.0+tilolang",
                ),
                (
                    Path::new("/usr/lib/tilo/runtimes/tilo/2026.10.1"),
                    "2026.10.1",
                ),
                runtime_portal::process_link::STORAGE_FD,
                Path::new("/usr/libexec/tilo-launcher"),
                true,
                Some((SeccompProfile::TiloWebEngine, true)),
            );
            assert!(app_window.contains(&"--share-net".to_owned()));
            assert!(app_window.windows(2).any(|pair| pair == ["--proc", "/proc"]));
            assert!(
                !app_window.contains(&"--net-restricted".to_owned()),
                "sharing the host network is no restricted network"
            );
            let wrote: Vec<String> = app_window
                .windows(2)
                .filter(|w| w[0] == "--rw")
                .map(|w| w[1].clone())
                .collect();
            assert!(
                wrote.iter().any(|path| path == "/proc"),
                "the engine writes its id maps under /proc: {wrote:?}"
            );
            assert!(
                app_window
                    .windows(3)
                    .any(|w| w[0] == "--ro-bind-try" && w[1] == "/etc/resolv.conf"),
                "the shared network's resolver file is bound"
            );
            // The network grant reads the public trust store, and nothing of the private keys.
            let shim = app_window
                .iter()
                .position(|arg| arg == crate::landlock_shim::SANDBOX_EXEC_SUBCOMMAND)
                .expect("Landlock is applied");
            let rest = &app_window[shim..];
            for path in crate::profile::TLS_TRUST_PATHS {
                assert!(
                    app_window
                        .windows(3)
                        .any(|w| w[0] == "--ro-bind-try" && w[1] == *path && w[2] == *path),
                    "{path} is bound to the app window with a network grant: {app_window:?}"
                );
                assert!(
                    rest.windows(2)
                        .any(|window| window[0] == "--ro" && window[1] == *path),
                    "{path} is readable under Landlock with a network grant: {app_window:?}"
                );
            }
            assert!(
                !app_window
                    .iter()
                    .any(|arg| arg.starts_with("/etc/pki/tls/private")),
                "a private key directory is never bound: {app_window:?}"
            );
        }

        phase an_own_storage_is_a_workspace_and_a_name_and_nothing_above_them;
        // What the app host's account keeps is named by two plain parts within its own data: a
        // name that climbs out of it, or names more or less than both, is refused before any
        // directory is made.
        {
            for named in ["", "ws", "ws/", "/notes", "ws/..", "../notes", ".", "ws/a/b", "ws/a\0"] {
                let refused = own_storage(named).map(drop).unwrap_err();
                assert_eq!(
                    refused.kind(),
                    std::io::ErrorKind::InvalidInput,
                    "{named:?}: {refused}"
                );
            }
        }
    }
}
