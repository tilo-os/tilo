//! Tilo application launcher library surface.
//!
//! The launcher is implemented mostly as pure functions so the binary in `main.rs` is
//! just argv parsing + orchestration.

/// Where this machine's launcher is: a developer's `TILO_LAUNCHER_BIN` override in a build
/// that honours it, else the one lookup every launcher caller makes
/// ([`tilo_paths::launcher_binary`]).
#[must_use]
pub fn installed_binary() -> std::path::PathBuf {
    package_store::dev_env::dev_override("TILO_LAUNCHER_BIN")
        .map_or_else(tilo_paths::launcher_binary, Into::into)
}

/// What starts each line the launcher itself writes to the app's error output, apart from what
/// the app says there: whoever shows those lines to a person takes it off.
pub const SAYS: &str = "tilo-launcher: ";

/// The exit code a launch returns when the app it names is installed but asks for a newer Tilo
/// than this computer runs: the session tells the person so and offers Tilo's update, the only
/// step that helps, and no reopening.
pub const EXIT_NEEDS_NEWER_TILO: i32 = 76;

/// The sources this launcher was built from, by their digest (`build.rs`): what `tilo-launcher
/// build` prints, and what a program that starts the launcher checks it against, since the two
/// agree on its arguments and descriptors only when they were built from the same sources.
pub const BUILD: &str = env!("TILO_LAUNCHER_BUILD");

/// The subcommand that prints [`BUILD`].
pub const BUILD_SUBCOMMAND: &str = "build";

/// An app's signed manifest and the payload it is verified against: the sandbox a window opened
/// for the app runs in, read by the launcher as the app's own launch reads it. It is plain data,
/// so a device that starts no launcher still names it: what a start reads a sandbox from is the
/// same everywhere, and only [`run`] turns it into one.
#[derive(Clone, Debug)]
pub struct AppSandbox {
    pub manifest: std::path::PathBuf,
    pub payload_root: std::path::PathBuf,
}

pub mod app_cgroup;
pub mod appdir;
#[cfg(target_os = "linux")]
pub mod audio_graph;
pub mod capabilities;
pub mod capture;
#[cfg(target_os = "linux")]
pub mod chromium_frame;
pub mod command;
#[cfg(target_os = "linux")]
pub mod dbus_proxy;
pub mod dev_env;
/// Shared network policy and proxies for local app connections and the web runtime.
#[cfg(any(unix, windows))]
pub mod egress_proxy;
#[cfg(target_os = "linux")]
mod fd;
#[cfg(target_os = "linux")]
pub mod gpu;
pub mod hardening;
#[cfg(target_os = "linux")]
#[cfg(target_os = "linux")]
pub mod host;
#[cfg(target_os = "linux")]
pub mod inherit;
#[cfg(target_os = "linux")]
pub mod landlock;
#[cfg(target_os = "linux")]
pub mod landlock_shim;
#[cfg(target_os = "linux")]
pub mod lease;
#[cfg(target_os = "linux")]
pub use sandbox_core::loader_preflight;
pub mod manifest;
#[cfg(target_os = "linux")]
pub mod memory_monitor;
pub mod memory_pressure;
pub mod mesa_seed;
#[cfg(target_os = "linux")]
pub mod netproxy;
#[cfg(target_os = "linux")]
pub mod owned_service;
pub mod performance;
pub mod priority;
pub mod profile;
#[cfg(target_os = "linux")]
pub mod provider_sandbox;
pub mod runtime;
// Where it lives: hosts that start no launcher hold the apps they start themselves
// (`runtime_portal::launch_hold`).
#[cfg(unix)]
pub use runtime_portal::launch_hold;
#[cfg(target_os = "linux")]
pub mod run;
#[cfg(target_os = "linux")]
pub mod runtime_resident;
#[cfg(target_os = "linux")]
pub mod sandbox;
#[cfg(target_os = "linux")]
pub mod sandbox_view;
pub mod scope;
pub mod seccomp;
pub mod services;
#[cfg(target_os = "linux")]
pub mod system_authority;
#[cfg(target_os = "linux")]
pub mod system_stats;
pub mod user_namespaces;
