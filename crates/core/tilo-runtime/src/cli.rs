//! The runtime executable's command line, shared by every host binary.

use crate::daemon;
use crate::profile;
use std::path::Path;
use std::{ffi::OsString, io};
use tilo_workspace_service::surfaces::installed_surface;

#[allow(
    clippy::disallowed_methods,
    reason = "called from `run` before tracing or any other thread starts, so no other thread can read the environment concurrently; the profile variables must reach this process and every child it spawns"
)]
fn configure_profile(profile: &Path) {
    for (name, path) in profile::environment(profile) {
        // SAFETY: this executable has not started any threads. Reusable host
        // code never mutates the environment; applications receive Command env.
        unsafe { std::env::set_var(name, path) };
    }
}

/// Runs this executable as the file chooser a confined app's request is
/// shown in, outside the daemon that holds the device identity.
pub const CHOOSER_HELPER_ARG: &str = "--file-chooser";

/// Prints which build this is, whether it honours developer environment overrides and whether it
/// has the daemon's dev mode, and exits: an image's composition reads it back from the release
/// daemon it lays in (`os/scripts/check-release-binaries.sh`).
pub const VERSION_ARG: &str = "--version";

/// Prints this computer's device as JSON (its key, label and the people whose certificate names
/// it), as its running daemon answers it, and exits.
pub const DEVICE_INFO_ARG: &str = "--device-info";

/// Founds this computer's person through its running daemon (`devices#found`), as the first
/// `tilo` command does, and exits: a development session's start has no `tilo` beside it, and
/// the call is answered pending while the person's services start, so it is followed to the
/// person or to the reason they were not founded.
pub const FOUND_PERSON_ARG: &str = "--found-person";

/// Prints the tools a workspace's MCP server offers an agent, as JSON, and exits.
pub const TOOLS_JSON_ARG: &str = "--tools-json";

/// Prints what each workspace a state directory keeps holds where its types' readers are not,
/// and how many members it has: counts only, read without opening anything for writes or
/// repairing it. Takes the workspaces directory and the surface directory beside it.
pub const READERS_REPORT_ARG: &str = "--readers-report";

/// Runs this executable as the consent prompt shown before a confined app
/// first captures from a camera or microphone (macOS).
pub const CONSENT_HELPER_ARG: &str = "--device-consent";

/// Decide changes against the app surfaces in the content store this runtime's apps keep their
/// content in, the store of the apps this device installed, and those members sent: an app
/// another process of this device installed after the daemon started is one whose signed surface
/// this process was never handed, and its changes are decided by it. The program does this
/// before anything else; a test that runs the daemon as the program does too.
pub fn decide_against_installed_surfaces() {
    let content = tilo_content_device::for_app();
    tilo_app_host::decide_receipt_against_surfaces(move |_, hash| {
        content
            .read(hash)
            .or_else(|| installed_surface(hash))
            .or_else(|| tilo_workspace_service::surfaces::read(hash))
    });
}

fn run() -> io::Result<()> {
    let arguments: Vec<OsString> = std::env::args_os().skip(1).collect();
    // Which build this is, before anything reads a store or starts a thread.
    if first_argument_is(&arguments, VERSION_ARG) {
        // The dev mode is the same gate as the developer overrides: an image reads both from the
        // bytes it lays in (`os/scripts/check-release-binaries.sh`).
        println!(
            "{} {}",
            package_store::dev_env::version_line("tilo-runtime", env!("CARGO_PKG_VERSION")),
            package_store::dev_env::DEV_SEAT_TAG
        );
        return Ok(());
    }
    decide_against_installed_surfaces();
    // The tools a hosted workspace offers an agent, without a workspace or a session:
    // `tools/docs/reference/mcp_tools.py` writes their reference from this answer, so the page
    // is the server's own list.
    if first_argument_is(&arguments, TOOLS_JSON_ARG) {
        println!("{}", tilo_mcp::tools_json());
        return Ok(());
    }
    // What each workspace a server's state directory keeps holds where its types' readers are
    // not: counts an operator reads with the daemon stopped, and nothing written.
    if first_argument_is(&arguments, READERS_REPORT_ARG) {
        let [_, workspaces, surfaces] = arguments.as_slice() else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!(
                    "{READERS_REPORT_ARG} takes a workspaces directory and a surfaces directory"
                ),
            ));
        };
        let reports = tilo_workspace_service::readers_report::read_state(
            Path::new(workspaces),
            Path::new(surfaces),
        )
        .map_err(io::Error::other)?;
        for (name, report) in reports {
            for line in report.lines(&name) {
                println!("{line}");
            }
        }
        return Ok(());
    }
    // What this computer's device is, as its daemon answers it: a workspace VM's keeper reads it
    // to learn the device its daemon logged in as. Only the daemon reads the device's key.
    if first_argument_is(&arguments, DEVICE_INFO_ARG) {
        let info = tilo_device_identity::login::daemon::DeviceActions::here(
            tilo_api::calls::device_keys(),
        )
        .map_err(io::Error::other)?
        .ask("info", serde_json::json!({}))
        .map_err(|refusal| io::Error::other(format!("this computer's device: {refusal}")))?;
        println!("{info}");
        return Ok(());
    }
    if first_argument_is(&arguments, FOUND_PERSON_ARG) {
        return found_person();
    }
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    if first_argument_is(&arguments, CHOOSER_HELPER_ARG) {
        return tilo_dialogs::chooser_helper::run_chooser_helper();
    }
    #[cfg(target_os = "macos")]
    if first_argument_is(&arguments, CONSENT_HELPER_ARG) {
        return tilo_dialogs::confined::run_consent_helper();
    }
    let args = daemon::parse_args(arguments)?;
    if args.mode != daemon::Mode::Connect && !matches!(args.mode, daemon::Mode::RunApp { .. }) {
        if args.standalone {
            daemon::validate_profile(&args.profile)?;
            // Verification can start document workers. Set the environment first,
            // but create no service directories until every workspace checks out.
            configure_profile(&args.profile);
        } else {
            crate::daemon_args::judge_profile(&args.profile, &tilo_machine::SystemProfile::here())?;
        }
        let state =
            tilo_paths::state_dir().ok_or_else(|| io::Error::other("no device state directory"))?;
        let device = tilo_device_identity::login::device_place_in(&state);
        tilo_workspace_service::workspaces::preflight_workspaces(
            &tilo_workspace_service::own_device::workspaces_dir(&device),
        )?;
        if args.standalone {
            profile::prepare_environment(&args.profile)?;
        } else {
            tilo_files::native::private::directory(&args.profile)?;
        }
    }
    let _ = tracing_subscriber::fmt()
        .with_env_filter(log_filter(std::env::var("RUST_LOG").ok().as_deref()))
        .with_writer(std::io::stderr)
        .try_init();
    match args.mode {
        daemon::Mode::Daemon => daemon::serve(&args.profile),
        #[cfg(target_os = "linux")]
        daemon::Mode::PairDevices => daemon::serve_with_device_approval(&args.profile),
        daemon::Mode::Connect => daemon::connect(
            &args.profile,
            args.standalone,
            args.forward.as_ref(),
            args.workspace.as_deref(),
        ),
        daemon::Mode::RunApp { app_id, workspace } => {
            daemon::run_app(&args.profile, &app_id, workspace.as_deref())
        }
    }
}

/// The daemon's log filter for a `RUST_LOG` of `rust_log` (`info` when unset). What its apps'
/// processes say, and the other lines a device's log always keeps, stay on whatever it says: a
/// development session's `warn` would otherwise drop every line a tilolang process wrote, the
/// only account of how it failed.
pub(crate) fn log_filter(rust_log: Option<&str>) -> tracing_subscriber::EnvFilter {
    tracing_subscriber::EnvFilter::new(tilo_startup_metrics::log_directives(Some(
        rust_log.unwrap_or("info"),
    )))
}

/// Whether the command line's first argument is `argument`: what names one of this program's
/// own modes, which run before the daemon's arguments are read.
fn first_argument_is(arguments: &[OsString], argument: &str) -> bool {
    arguments.first().is_some_and(|first| first == argument)
}

/// Founds this computer's person through its running daemon, followed to the person or to the
/// reason there is none: what a development session's start asks, as `tilo`'s first command does.
fn found_person() -> io::Result<()> {
    tilo_api::daemon::this_computer()
        .and_then(|place| place.found(&tilo_api::daemon::Founding::default()))
        .map_err(io::Error::other)?;
    Ok(())
}

/// Run the executable named `program`, serving the Automerge isolation workers that re-enter it
/// on their way. Call it from `main`, before starting any thread.
#[must_use]
pub fn host(program: &str) -> std::process::ExitCode {
    // Untrusted Automerge bytes are decoded in worker processes started from
    // this executable; each of them is served here and exits.
    if let Some(code) = tilo_automerge_isolate::dispatch_early() {
        return std::process::ExitCode::from(code);
    }
    // A workspace's render service is this executable in its own mode, started by the render
    // broker this daemon serves while no session does. A static musl build carries none of it:
    // a Linux machine's libgbm is the distribution's, never a static one.
    #[cfg(all(target_os = "linux", not(target_env = "musl")))]
    {
        let args: Vec<String> = std::env::args().skip(1).collect();
        if let Some(code) = tilo_render_service::dispatch(&args) {
            return code;
        }
        if let Ok(program) = std::env::current_exe() {
            crate::apps::render_services_run_as(program);
        }
    }
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{program}: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    /// A change naming a surface a member sent is decided by it, as the workspace service keeps it.
    #[test]
    fn a_surface_a_member_sent_decides_the_changes_that_name_it() {
        let name = "a_surface_a_member_sent_decides_the_changes_that_name_it";
        if !tilo_test_env::in_own_process_here(module_path!(), name) {
            return;
        }
        let surface = br#"{"format":2,"resources":[{"fields":[{"path":"title","type":"string"}],"kind":"tilo.notes.note","label":"Note","verbs":[{"id":"type","kind":"undoable"}],"version":1}]}"#;
        let (kept, hash) = (tempfile::tempdir().unwrap(), blake3::hash(surface));
        std::fs::write(kept.path().join(hash.to_hex().as_str()), surface).unwrap();
        tilo_workspace_service::surfaces::keep_in(kept.path());
        super::decide_against_installed_surfaces();
        let (workspace, app, document) = ("w", "tilo.notes", "*/tilo.notes.note#0");
        let written = collab_types::WrittenDocument {
            workspace,
            app,
            document,
        };
        let surfaces = tilo_peer_state::default_surfaces();
        let found = surfaces
            .source()
            .and_then(|it| it.surface(&written, None, Some(hash.as_bytes())));
        assert!(found.is_some(), "decided by the surface a member sent");
    }
}
