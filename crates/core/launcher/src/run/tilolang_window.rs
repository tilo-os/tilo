//! The tilolang window: a window process the session starts in a workspace and binds to the app
//! whose window is asked for (`tilolang_process::window::spare`). A spare is a window of no app
//! yet; a window opened for an app is started with that app's manifest, so it runs in the
//! sandbox the app declares.
//!
//! It holds the tilolang runtime and the Tilo runtime it runs on (their fonts among them), its
//! workspace's render service, the filtered accessibility bus, and the link the session hands it
//! with its release, over which it is sent its Wayland connection and bound. A window opened for
//! an app also holds the app's sandbox: its seccomp profile, its declared network, its scratch
//! directories and the `/proc` rule the engine's own user namespace needs. The app's code still
//! runs in the tilolang host; the window is presentation and the page engine.

use super::{
    LaunchError, LaunchOptions, compile_app_baseline, find_linked_runtimes, stage_seccomp_blob,
};
use crate::seccomp::{SeccompProfile, SyscallGrants, compile_clone3_compat};
use std::os::fd::{AsRawFd as _, OwnedFd, RawFd};
use std::path::Path;
use std::process::Command;

mod renewal;
pub use renewal::renew_page_connection;

/// The subcommand the session starts a spare window with.
pub const SUBCOMMAND: &str = "tilolang-window";

/// The seccomp filters' descriptors in the sandbox's setup.
const CLONE3_COMPAT_FD: RawFd = crate::services::CLONE3_COMPAT_SECCOMP_CHILD_FD;
const BASELINE_FD: RawFd = crate::services::BASELINE_SECCOMP_CHILD_FD;

/// Where the window's home and runtime directory are: empty, and gone with the window.
const HOME: &str = "/run/tilo/window";

/// What a window is started with.
#[derive(Clone, Debug)]
pub struct WindowLaunch {
    /// The tilolang runtime, `tilolang/<version>`.
    pub runtime: String,
    /// The Tilo runtime its binary runs on, `tilo-runtime/<version>`.
    pub app_runtime: String,
    /// The workspace whose apps it is bound to one of.
    pub workspace: String,
    /// The app it is opened for; `None` for a spare, a window of no app yet that only the
    /// default-profile apps may be bound to.
    pub app: Option<super::AppSandbox>,
}

/// Connections made by the launcher before the sandbox closes. The page window's native
/// connection serves only the vault's page calls, under the daemon's launch record.
#[derive(Debug, Default)]
pub struct WindowServices {
    pub render: Option<RawFd>,
    pub page: Option<RawFd>,
    pub clipboard: Option<RawFd>,
}

impl WindowServices {
    /// The environment and the sandbox must name the same open descriptors.
    fn for_window(
        &self,
        app: Option<&crate::manifest::ManifestView>,
    ) -> impl Iterator<Item = (&'static str, RawFd)> + Clone {
        [
            (tilo_render_protocol::broker::SERVICE, self.render),
            (
                crate::services::NATIVE_SERVICE,
                self.page.filter(|_| browser_window(app)),
            ),
            (
                crate::services::CLIPBOARD_SERVICE,
                self.clipboard.filter(|_| browser_window(app)),
            ),
        ]
        .into_iter()
        .filter_map(|(name, fd)| fd.map(|fd| (name, fd)))
    }
}

/// A page window is started for the signed Browser package. A spare has no app
/// and an app's code runs in another process, neither of which gets this link.
fn browser_window(app: Option<&crate::manifest::ManifestView>) -> bool {
    app.is_some_and(|app| {
        app.package_id == tilo_app_id::apps::BROWSER
            && app.declares_capability("webview")
            && crate::seccomp::manifest_profile(&app.sandbox, &app.package_id)
                == SeccompProfile::TiloWebEngine
    })
}

/// The bubblewrap arguments of a window on the verified tilolang runtime bundle `runtime_root` of
/// `version`, running on the verified Tilo runtime `app_runtime` (its root and version), in
/// `workspace`, reaching `services`, with the launcher's own binary at `shim` for Landlock, and
/// with `share_net` when the app it is opened for reaches the host network.
///
/// `app` is the manifest of the app the window is opened for: its sandbox's scratch directories,
/// its own process's procfs and the `/proc` rule an engine's user namespace needs are granted as
/// the app's own launch grants them. A spare holds no app: it gets none of them.
#[must_use]
pub fn bwrap_argv(
    (runtime_root, version): (&Path, &str),
    app_runtime: (&Path, &str),
    workspace: &str,
    services: &WindowServices,
    shim: &Path,
    app: Option<&crate::manifest::ManifestView>,
    share_net: bool,
) -> Vec<String> {
    use runtime_portal::process_link::{CHILD_FD, FD_ENV, SPARE_ENV};
    let runtime_mount = crate::sandbox::runtime_mount_for(version);
    let mut argv: Vec<String> = [
        "--unshare-all",
        "--die-with-parent",
        "--new-session",
        "--proc",
        "/proc",
        "--dev",
        "/dev",
        "--tmpfs",
        "/tmp",
        "--tmpfs",
        HOME,
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    // The app's declared network, as the launcher gives the app's own launch: the host's, or none.
    if share_net {
        argv.push("--share-net".to_owned());
    }
    crate::sandbox::push_clean_environment(&mut argv);
    // A measured session's window says where its bound launch's time went, as an app does.
    crate::sandbox::push_startup_metrics(&mut argv);
    for (name, value) in [
        (FD_ENV.to_owned(), CHILD_FD.to_string()),
        (SPARE_ENV.to_owned(), "1".to_owned()),
        ("HOME".to_owned(), HOME.to_owned()),
        ("XDG_RUNTIME_DIR".to_owned(), HOME.to_owned()),
        (
            crate::sandbox::WORKSPACE_ID_ENV.to_owned(),
            workspace.to_owned(),
        ),
    ] {
        argv.extend(["--setenv".to_owned(), name, value]);
    }
    let connections = services.for_window(app);
    for (name, fd) in connections.clone() {
        argv.extend([
            "--setenv".to_owned(),
            crate::sandbox::svc_env_var(name),
            fd.to_string(),
        ]);
    }
    // A window of no app yet may be bound to any tilolang app, and an app may draw with a
    // runtime of its own (the Browser's Chromium engine): the person's store of bundles stands
    // where a sandbox looks for one, read-only, and is what the window may read and run.
    let store = runtime_bundle::bundle_root()
        .ok()
        .filter(|root| root.is_dir());
    if let Some(store) = &store {
        crate::sandbox::push_runtime_store(&mut argv, store);
    }
    crate::sandbox::push_runtime_bundle(&mut argv, Some(app_runtime));
    let _ = crate::sandbox::push_required_runtime(&mut argv, runtime_root, version);
    // A page window opened for an app reaches the network that app was granted when its egress
    // is unrestricted; a filtered allowlist is not proxied here, so it reaches none.
    let network = if share_net {
        crate::profile::NetworkGrant::HOST
    } else {
        crate::profile::NetworkGrant::NONE
    };
    crate::profile::push_system_profile(&mut argv, network);
    // Landlock inside the namespace, through the launcher's own binary: read and execute the
    // runtimes, read the system profile, write only its empty home; the app's network, and its
    // scratch directories and engine namespaces, exactly as the app's own launch carries them.
    argv.extend([
        "--ro-bind".to_owned(),
        shim.display().to_string(),
        super::SHIM_MOUNT_PATH.to_owned(),
        super::SHIM_MOUNT_PATH.to_owned(),
        crate::landlock_shim::SANDBOX_EXEC_SUBCOMMAND.to_owned(),
        "--ro".to_owned(),
        runtime_mount.display().to_string(),
    ]);
    if store.is_some() {
        argv.extend([
            "--ro".to_owned(),
            crate::sandbox::RUNTIME_STORE_MOUNT.to_owned(),
        ]);
    }
    super::push_runtime_landlock_rules(&mut argv, Some(app_runtime));
    for path in crate::profile::landlock_ro_paths(network) {
        argv.extend(["--ro".to_owned(), path.display().to_string()]);
    }
    // What the app's own sandbox writes and reads of its own process: `/tmp` and `/dev` (a page
    // engine opens `/dev/null` for every process it starts), a script runtime's own procfs, and
    // the `/proc` an engine's user, PID and network namespaces write their id maps under.
    if let Some(app) = app {
        super::push_scratch_and_engine_rules(&mut argv, app);
    }
    argv.extend([
        "--rw-noexec".to_owned(),
        HOME.to_owned(),
        "--keep-fd".to_owned(),
        CHILD_FD.to_string(),
    ]);
    if !share_net {
        argv.push("--net-restricted".to_owned());
    }
    for (_, fd) in connections {
        argv.extend(["--keep-fd".to_owned(), fd.to_string()]);
    }
    argv.extend([
        "--".to_owned(),
        runtime_mount
            .join(crate::manifest::TILOLANG_BIN)
            .display()
            .to_string(),
    ]);
    argv
}

/// The shell vouches for the launcher on this socket. Never send a socket path,
/// the person's own endpoint, or a connection of the app's logic process.
fn page_connection(
    app: Option<&crate::manifest::ManifestView>,
    no_services: bool,
) -> Result<Option<crate::services::ResolvedService>, LaunchError> {
    if !browser_window(app) {
        return Ok(None);
    }
    let mut service = crate::services::native_part_requirement();
    service.requirement = tilo_app_package::manifest::Requirement::Optional;
    let services = std::collections::BTreeMap::from([(service.protocol.clone(), service)]);
    Ok(crate::services::resolve_service_binds(&services, no_services)?.pop())
}

/// Start the spare window `launch` on `link` and wait for it to end.
pub fn launch_tilolang_window(
    launch: &WindowLaunch,
    link: OwnedFd,
    opts: &LaunchOptions,
) -> Result<std::process::ExitStatus, LaunchError> {
    let ((runtime_root, version), (app_root, app_version)) =
        find_linked_runtimes(SUBCOMMAND, &launch.runtime, &launch.app_runtime, opts)?;
    let bin = crate::manifest::TILOLANG_BIN;
    if !runtime_root.join(bin).is_file() {
        return Err(LaunchError::Io(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("the runtime {} has no {bin}", launch.runtime),
        )));
    }
    // The workspace's render service, asked for by the workspace: the window draws for whichever
    // of its apps it is bound to.
    let render = crate::services::resolve_render_bind(
        SUBCOMMAND,
        Some(&launch.workspace),
        opts.no_services,
    )?;
    let shim = match &opts.sandbox_shim_bin {
        Some(shim) => shim.clone(),
        None => std::env::current_exe()?,
    };
    // An app's window runs in that app's sandbox: the manifest is read here, as the app's own
    // launch reads it, and the profile, the scratch and engine rules and the network come from
    // it. A spare holds no app, so it gets the default profile, none of those rules, and no
    // network.
    let manifest = match &launch.app {
        Some(app) => Some(crate::manifest::read_manifest(&app.manifest)?),
        None => None,
    };
    let page = page_connection(manifest.as_ref(), opts.no_services)?;
    // Connect the window's controls to this session alone. A missing session
    // or a refused service leaves no connection to a surrounding desktop.
    let clipboard = page.as_ref().and_then(|_| {
        crate::services::resolve_clipboard_bind_at(
            &crate::services::socket_for(crate::services::CLIPBOARD_SERVICE),
            opts.no_services,
        )
    });
    let (share_net, seccomp) = match (&manifest, &launch.app) {
        (Some(manifest), Some(app)) => {
            let capabilities = super::resolve_capabilities(manifest, opts);
            let egress =
                crate::egress_proxy::egress_decision(manifest, &capabilities, &app.payload_root);
            if matches!(egress, crate::egress_proxy::EgressDecision::Filtered(_)) {
                tracing::warn!(
                    app = %manifest.package_id,
                    "a window's allowlisted network is not proxied: it reaches no network"
                );
            }
            (
                egress.shares_host_network(),
                super::stage_seccomp(manifest, SyscallGrants::default())?,
            )
        }
        _ => (
            false,
            super::seccomp_fds::SeccompFds {
                clone3_compat: stage_seccomp_blob(&compile_clone3_compat()?)?,
                baseline: stage_seccomp_blob(&compile_app_baseline(
                    SeccompProfile::default(),
                    SyscallGrants::default(),
                )?)?,
            },
        ),
    };
    let (clone3, baseline) = (seccomp.clone3_compat, seccomp.baseline);
    let mut argv = vec![
        "--add-seccomp-fd".to_owned(),
        CLONE3_COMPAT_FD.to_string(),
        "--add-seccomp-fd".to_owned(),
        BASELINE_FD.to_string(),
    ];
    argv.extend(bwrap_argv(
        (&runtime_root, &version),
        (&app_root, &app_version),
        &launch.workspace,
        &WindowServices {
            render: render.as_ref().map(|render| render.child_fd),
            page: page.as_ref().map(|service| service.child_fd),
            clipboard: clipboard.as_ref().map(|service| service.child_fd),
        },
        &shim,
        manifest.as_ref(),
        share_net,
    ));
    let mut command = Command::new(opts.bwrap_bin.clone().unwrap_or_else(|| "bwrap".into()));
    command
        .args(&argv)
        .env_clear()
        .stdin(std::process::Stdio::null());
    let mut placed = vec![
        (link.as_raw_fd(), runtime_portal::process_link::CHILD_FD),
        (clone3.as_raw_fd(), CLONE3_COMPAT_FD),
        (baseline.as_raw_fd(), BASELINE_FD),
    ];
    for service in [render.as_ref(), page.as_ref(), clipboard.as_ref()]
        .into_iter()
        .flatten()
    {
        placed.push((service.host.as_raw_fd(), service.child_fd));
    }
    crate::inherit::hand_down(&mut command, placed, false);
    let status = renewal::run(&mut command, manifest.as_ref(), page.as_ref(), opts)?;
    drop((link, clone3, baseline, render, page, clipboard));
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn values(argv: &[String], flag: &str) -> Vec<String> {
        argv.windows(2)
            .filter(|window| window[0] == flag)
            .map(|window| window[1].clone())
            .collect()
    }

    fn set(argv: &[String], name: &str) -> Option<String> {
        argv.windows(3)
            .find(|window| window[0] == "--setenv" && window[1] == name)
            .map(|window| window[2].clone())
    }

    #[test]
    fn a_spare_window_holds_its_runtimes_its_link_and_no_app() {
        let argv = bwrap_argv(
            (Path::new("/system/tilolang"), "0.1.0+tilolang"),
            (Path::new("/system/tilo-runtime"), "0.1.0"),
            "c0ffee00-0000-4000-8000-000000000001",
            &WindowServices {
                render: Some(9),
                page: Some(17),
                clipboard: Some(38),
            },
            Path::new("/usr/libexec/tilo-launcher"),
            None,
            false,
        );
        assert_eq!(
            set(&argv, runtime_portal::process_link::SPARE_ENV).as_deref(),
            Some("1")
        );
        assert_eq!(
            set(&argv, crate::sandbox::WORKSPACE_ID_ENV).as_deref(),
            Some("c0ffee00-0000-4000-8000-000000000001")
        );
        assert_eq!(set(&argv, "TILO_SVC_RENDER_FD").as_deref(), Some("9"));
        assert_eq!(
            values(&argv, "--keep-fd"),
            [
                runtime_portal::process_link::CHILD_FD.to_string(),
                "9".to_owned()
            ]
        );
        // Nothing of an app: no package, no app data, no app identity, no display socket.
        for name in [
            "TILO_PACKAGE_ID",
            "TILO_APP_MODULE",
            "TILO_SVC_IDENTITY_FD",
            "TILO_SVC_COLLAB_FD",
            "TILO_SVC_NATIVE_FD",
            "TILO_SVC_CLIPBOARD_FD",
            "WAYLAND_DISPLAY",
        ] {
            assert_eq!(set(&argv, name), None, "{name} is no spare window's");
        }
        assert_eq!(values(&argv, "--rw-noexec"), [HOME]);
        assert!(argv.iter().any(|arg| arg == "--net-restricted"));
        // A spare holds no app's sandbox: no scratch directory and no engine's `/proc` are writable.
        let rw = values(&argv, "--rw");
        assert!(!rw.iter().any(|path| path == "/dev"), "{rw:?}");
        assert!(!rw.iter().any(|path| path == "/tmp"), "{rw:?}");
        assert!(!rw.iter().any(|path| path == "/proc"), "{rw:?}");
        assert_eq!(
            argv.last().map(String::as_str),
            Some("/run/tilo-runtime/0.1.0+tilolang/bin/tilolang-process")
        );
    }

    pub(super) fn browser_manifest() -> crate::manifest::ManifestView {
        crate::manifest::ManifestView::from_toml_str(&format!(
            "[package]\nid = \"so.tilo.browser\"\nversion = \"0.1.0\"\nkind = \"app\"\n\
             [publisher]\nidentity = \"ed25519:{}\"\n\
             [sandbox]\nnamespaces = [\"user\", \"pid\", \"uts\", \"ipc\", \"mount\", \"net\"]\n\
             seccomp = \"tilo-web-engine\"\nlandlock = \"strict\"\n\
             [sandbox.net]\nmode = \"host\"\n\
             [capabilities]\nrequired = [\"webview\"]\n\
             [entrypoint]\nbin = \"bin/tilolang-process\"\n",
            "00".repeat(32)
        ))
        .expect("the browser's manifest")
    }

    /// A window opened for an app that declares the web engine's sandbox runs in it: the engine's
    /// user, PID and network namespaces are allowed, its id maps are writable under `/proc`, the
    /// host network the app declares is shared, and its scratch directories are writable, so the
    /// engine it starts can open `/dev/null` and put its profile in `/tmp`. The default window,
    /// which a spare is, is refused every one of them.
    #[test]
    fn a_window_opened_for_the_browser_runs_in_the_apps_sandbox() {
        let browser = browser_manifest();
        let argv = bwrap_argv(
            (Path::new("/system/tilolang"), "0.1.0+tilolang"),
            (Path::new("/system/tilo-runtime"), "0.1.0"),
            "c0ffee00-0000-4000-8000-000000000001",
            &WindowServices {
                render: None,
                page: Some(17),
                clipboard: Some(38),
            },
            Path::new("/usr/libexec/tilo-launcher"),
            Some(&browser),
            true,
        );
        assert_eq!(set(&argv, "TILO_SVC_NATIVE_FD").as_deref(), Some("17"));
        assert_eq!(set(&argv, "TILO_SVC_CLIPBOARD_FD").as_deref(), Some("38"));
        assert!(values(&argv, "--keep-fd").iter().any(|fd| fd == "38"));
        assert!(values(&argv, "--keep-fd").iter().any(|fd| fd == "17"));
        let mut other = browser.clone();
        other.capabilities.clear();
        assert!(!browser_window(Some(&other)));
        let mut other = browser;
        other.package_id = "com.example.reader".to_owned();
        assert!(!browser_window(Some(&other)));
        assert!(
            argv.iter().any(|arg| arg == "--share-net"),
            "the app's host network is shared"
        );
        assert!(
            !argv.iter().any(|arg| arg == "--net-restricted"),
            "sharing the host network is no restricted network"
        );
        let rw = values(&argv, "--rw");
        for path in ["/dev", "/tmp", "/proc"] {
            assert!(
                rw.iter().any(|held| held == path),
                "the app's window writes {path} as the app's own launch does: {rw:?}"
            );
        }
        assert!(
            argv.windows(3)
                .any(|window| window[0] == "--ro-bind-try" && window[1] == "/etc/resolv.conf"),
            "the shared network's resolver file is bound"
        );
        assert_eq!(
            sandbox_core::seccomp::testing::probe_namespaces_under(SeccompProfile::TiloWebEngine),
            0,
            "the web engine's user, PID and network namespaces are allowed"
        );
        // An app the image does not entitle to the nested sandbox is refused the namespaces and
        // the `chroot` its engine would build them with: the profile it asks for resolves to the
        // default one.
        assert_eq!(
            crate::seccomp::resolve_profile("tilo-web-engine", "com.example.evil").applied,
            SeccompProfile::TiloDefault
        );
        assert_eq!(
            sandbox_core::seccomp::testing::probe_namespaces_under(SeccompProfile::default()),
            0,
            "the default profile refuses every namespace it is asked for"
        );
    }
}
