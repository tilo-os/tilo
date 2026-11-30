//! The launcher's `run` command line, as the programs that start a launch build it.
//!
//! One definition of every flag: the launcher parses it with clap, and a program that starts
//! `tilo-launcher run` fills [`RunArgs`] and takes [`RunArgs::to_argv`], so a flag cannot come
//! to mean two things.

use std::path::PathBuf;

/// Every field of the launcher's `run` subcommand.
#[allow(
    clippy::struct_excessive_bools,
    reason = "each bool is an independent CLI flag; grouping them would move the same toggles into \
              a sub-struct destructured back apart at the one call site"
)]
#[derive(Debug, Clone, Default, clap::Args)]
pub struct RunArgs {
    /// Path to the package manifest (TOML).
    #[arg(long)]
    pub manifest: PathBuf,
    /// Refuse if the actual signed installation differs from this root.
    #[arg(long)]
    pub expected_package_hash: Option<String>,
    /// Directory containing the unpacked package payload.
    #[arg(long)]
    pub payload_root: PathBuf,
    /// Explicit runtime bundle path.
    #[arg(long)]
    pub runtime: Option<PathBuf>,
    /// Skip well-known service-socket resolution; required services warn instead of failing.
    #[arg(long)]
    pub no_services: bool,
    /// Bind the minimum host libs a dynamically-linked ELF needs.
    #[arg(long, hide = true)]
    pub minimal_libs: bool,
    /// Escape hatch: fall back to `--minimal-libs` when the manifest declares a runtime but no
    /// bundle is installed.
    #[arg(long)]
    pub allow_missing_runtime: bool,
    /// Accept an unsigned runtime bundle.
    #[arg(long)]
    pub allow_unsigned_runtime: bool,
    /// Require the runtime bundle's publisher to equal this Ed25519 pubkey (hex); by default any
    /// signed publisher is accepted.
    #[arg(long)]
    pub require_runtime_publisher: Option<String>,
    /// Host Wayland socket path the app should connect to.
    #[arg(long)]
    pub wayland_socket: Option<PathBuf>,
    /// Workspace (collaboration workspace) this launch belongs to, forwarded as `TILO_WORKSPACE_ID`
    /// — the cluster id CRDT deltas are addressed to, so two apps with the same value can
    /// collaborate.
    #[arg(long)]
    pub workspace_id: Option<String>,
    /// JSON file holding the capabilities (`Vec<CapOverride>`) the user granted, written by the
    /// compositor before spawning.
    #[arg(long)]
    pub capabilities: Option<PathBuf>,
    /// JSON file holding what the person gave this app a choice on, written by the session
    /// before spawning: each bound into the sandbox at its reference.
    #[arg(long)]
    pub grants: Option<PathBuf>,
    /// Host-staged governance identity projection; read-only and Files only.
    #[arg(long)]
    pub trusted_identities: Option<PathBuf>,
    /// App id the caller launched; must equal the manifest's package id.
    #[arg(long)]
    pub app_id: Option<String>,
    /// The DRM render node the compositor renders on.
    #[arg(long)]
    pub render_node: Option<PathBuf>,
    /// A document for the app to open on start, as `argv[1]`.
    #[arg(long)]
    pub open: Option<PathBuf>,
    /// A validated URI for the app to handle.
    #[arg(long, conflicts_with = "open")]
    pub open_uri: Option<String>,
    /// Open `--open-uri` in a window that browses as a visitor, without the person's sign-ins: the
    /// app is handed `runtime_portal::process_link::VISITOR_WINDOW_FLAG` after the address.
    #[arg(long, requires = "open_uri")]
    pub open_as_visitor: bool,
    /// Launch this package's headless entrypoint as a desktop-managed service.
    #[arg(long, conflicts_with_all = ["wayland_socket", "open", "open_uri"])]
    pub service: bool,
    /// Launch this package's native part, its program for this machine's target, in place of
    /// its entrypoint: only with the person's `native` answer in `--capabilities`
    /// (`LaunchMode::Native`).
    #[arg(long, conflicts_with_all = ["service", "open", "open_uri", "tilolang_connector"])]
    pub native: bool,
    /// A tilolang app's connector for the origin named (`imap`), not a window: the process the
    /// session runs for an app whose types hold an outside service's resources, with the socket its
    /// instances attach over (`LaunchOptions::tilolang_connector`).
    #[arg(long, conflicts_with_all = ["service", "wayland_socket", "open", "open_uri"])]
    pub tilolang_connector: Option<String>,
    /// The connection to the app's origin connector the device's daemon made, handed to this
    /// process as the `tilolang-origin-reader` service (`LaunchOptions::tilolang_origin_reader`).
    #[arg(long, conflicts_with_all = ["service", "tilolang_connector"])]
    pub tilolang_origin_reader: bool,
    /// A service whose connection the device's daemon made for this launch and hands it with
    /// the release, in the order named (`LaunchOptions::handed_services`): the launch connects
    /// none of these by path.
    #[arg(long = "handed-service", hide = true)]
    pub handed_services: Vec<String>,
    /// A directory a capture writes into, as the device that started it opened it: one
    /// directory descriptor is released with the launch per `--capture-write`, in the same
    /// order, because a launch started as another account cannot reach the path
    /// (`LaunchOptions::capture_writes`).
    #[arg(long = "capture-write", hide = true)]
    pub capture_writes: Vec<PathBuf>,
    /// The app store the daemon that decided this launch resolved the app in: the launch
    /// verifies the app against it, never against the store its own environment names
    /// (`LaunchOptions::apps_store`).
    #[arg(long = "apps-data-dir", hide = true)]
    pub apps_data_dir: Option<PathBuf>,
    /// Its system store, when it reads one.
    #[arg(long = "apps-system-dir", hide = true)]
    pub apps_system_dir: Option<PathBuf>,
    /// Trusted service argv, forwarded verbatim after the entrypoint.
    #[arg(trailing_var_arg = true, allow_hyphen_values = true)]
    pub rest: Vec<String>,
}

impl RunArgs {
    /// The launcher's own argv, `run` first: the flags set here, then the app's argv after `--`.
    #[must_use]
    pub fn to_argv(&self) -> Vec<String> {
        fn push(argv: &mut Vec<String>, name: &str, value: &str) {
            argv.push(format!("--{name}"));
            argv.push(value.to_owned());
        }
        fn push_path(argv: &mut Vec<String>, name: &str, value: &std::path::Path) {
            argv.push(format!("--{name}"));
            argv.push(value.display().to_string());
        }
        let mut argv = vec!["run".to_owned()];
        push_path(&mut argv, "manifest", &self.manifest);
        if let Some(value) = &self.expected_package_hash {
            push(&mut argv, "expected-package-hash", value);
        }
        push_path(&mut argv, "payload-root", &self.payload_root);
        if let Some(value) = &self.runtime {
            push_path(&mut argv, "runtime", value);
        }
        if self.no_services {
            argv.push("--no-services".to_owned());
        }
        if self.minimal_libs {
            argv.push("--minimal-libs".to_owned());
        }
        if self.allow_missing_runtime {
            argv.push("--allow-missing-runtime".to_owned());
        }
        if self.allow_unsigned_runtime {
            argv.push("--allow-unsigned-runtime".to_owned());
        }
        if let Some(value) = &self.require_runtime_publisher {
            push(&mut argv, "require-runtime-publisher", value);
        }
        if let Some(value) = &self.wayland_socket {
            push_path(&mut argv, "wayland-socket", value);
        }
        if let Some(value) = &self.workspace_id {
            push(&mut argv, "workspace-id", value);
        }
        if let Some(value) = &self.capabilities {
            push_path(&mut argv, "capabilities", value);
        }
        if let Some(value) = &self.grants {
            push_path(&mut argv, "grants", value);
        }
        if let Some(value) = &self.trusted_identities {
            push_path(&mut argv, "trusted-identities", value);
        }
        if let Some(value) = &self.app_id {
            push(&mut argv, "app-id", value);
        }
        if let Some(value) = &self.render_node {
            push_path(&mut argv, "render-node", value);
        }
        if let Some(value) = &self.open {
            push_path(&mut argv, "open", value);
        }
        if let Some(value) = &self.open_uri {
            push(&mut argv, "open-uri", value);
        }
        if self.open_as_visitor {
            argv.push("--open-as-visitor".to_owned());
        }
        if self.service {
            argv.push("--service".to_owned());
        }
        if self.native {
            argv.push("--native".to_owned());
        }
        if let Some(value) = &self.tilolang_connector {
            push(&mut argv, "tilolang-connector", value);
        }
        if self.tilolang_origin_reader {
            argv.push("--tilolang-origin-reader".to_owned());
        }
        for value in &self.handed_services {
            push(&mut argv, "handed-service", value);
        }
        for value in &self.capture_writes {
            push_path(&mut argv, "capture-write", value);
        }
        if let Some(value) = &self.apps_data_dir {
            push_path(&mut argv, "apps-data-dir", value);
        }
        if let Some(value) = &self.apps_system_dir {
            push_path(&mut argv, "apps-system-dir", value);
        }
        argv.push("--".to_owned());
        argv.extend(self.rest.iter().cloned());
        argv
    }
}
