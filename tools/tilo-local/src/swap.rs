//! `cargo headless swap NAME`: an edit brought into the headless session this checkout runs.
//!
//! A tilolang app (`apps/tl/NAME`, or any package by its path: `examples/rust-tally`) is built against the session's runtime and installed into its
//! app store, which the open app takes over with its state: seconds. Anything else is
//! a program of the session's build: that program is built again (on t where t is at hand, only
//! what the edit reaches compiling) and put in place. A program the session keeps running (the
//! daemon, the shell, the model gateway, the supervisor) is restarted alone, the rest of the
//! session left as it was (the daemon takes the shell it serves with it); a program run for each use (the launcher, the installer, the CLI) is
//! simply the one the next use runs; anything else has the session's runner (`cargo headless`)
//! start the whole session again on it, its state kept.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::session::{self, HEADLESS_STATE, READY_FILE, RESTART_FILE};
use crate::{json, repo_root, seconds, target_dir};

const HELP: &str = "\
cargo headless swap NAME [--state DIR]: bring an edit into the running headless session.

  NAME a tilolang app (apps/tl/NAME, or a package's path from the checkout's
       root or absolute, such as examples/rust-tally): compiled and taken over
       by its open window, its state kept, in seconds
  NAME anything else, a program of the session's build (tilo-session,
       tilo-launcher, tilo-runtime, ...): that program is built again (on t, only
       what the edit reaches compiling) and put in place; the daemon
       (tilo-runtime), the shell (tilo-session), tilo-model-gateway and tilo-ush
       restart alone (the daemon with the shell it serves), a program run
       for each use (tilo-launcher, app, tilo, tilolang, ...) is the
       one the next use runs, and the session starts again on any other

  --state DIR   the session's state directory (default: target/headless)
";

pub fn main(args: &[String]) -> Result<ExitCode, String> {
    let repo = repo_root()?;
    let mut state = target_dir(&repo).join(HEADLESS_STATE);
    let mut name = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            "--state" => {
                let given = args.next().ok_or("--state needs a directory")?;
                state = std::env::current_dir()
                    .map_err(|error| error.to_string())?
                    .join(given);
            }
            other if other.starts_with('-') => {
                return Err(format!(
                    "unknown option {other} (cargo headless swap --help)"
                ));
            }
            other if name.is_none() => name = Some(other.to_owned()),
            other => return Err(format!("swap takes one NAME; {other} is a second")),
        }
    }
    let name =
        name.ok_or("swap needs the NAME of an app or program (cargo headless swap --help)")?;
    let ready = state.join(READY_FILE);
    let text = std::fs::read_to_string(&ready).map_err(|_| {
        format!(
            "no headless session is running from {}: start one with `cargo headless &`",
            state.display()
        )
    })?;
    let control = json::string_field(&text, "control").unwrap_or_default();
    if !Path::new(&control).exists() {
        return Err(format!(
            "the session at {} has stopped: start it again with `cargo headless &`",
            state.display()
        ));
    }
    let began = Instant::now();
    if let Some(package) = package_dir(&repo, &name) {
        swap_app(&repo, &state, &text, &package)?;
    } else {
        swap_program(&repo, &state, &ready, &name)?;
    }
    eprintln!("==> swapped {name} in {}", seconds(began.elapsed()));
    Ok(ExitCode::SUCCESS)
}

/// The tilolang package `name` names: an app under `apps/tl` by its directory's name, or any
/// package by its path, from the checkout's root or absolute.
fn package_dir(repo: &Path, name: &str) -> Option<PathBuf> {
    let dir = if name.contains('/') {
        repo.join(name)
    } else {
        repo.join("apps/tl").join(name)
    };
    dir.join("app.tl").is_file().then_some(dir)
}

/// The tilolang package in `package`, built into its signed package against the session's runtime and
/// installed into the session's app store, as the session's start installs it: a development
/// session's daemon follows that store and hands the new build to the app's open windows.
fn swap_app(repo: &Path, state: &Path, ready_text: &str, package: &Path) -> Result<(), String> {
    let name = package
        .file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned());
    let field = |key: &str| -> Result<PathBuf, String> {
        let value = json::string_field(ready_text, key).unwrap_or_default();
        if value.is_empty() {
            return Err(format!(
                "the session's ready file is missing `{key}`: restart with `cargo headless &`"
            ));
        }
        Ok(PathBuf::from(value))
    };
    let (bin, store) = (field("bin")?, field("store")?);
    let runtimes = store.join("runtimes");
    let version = std::fs::read_to_string(runtimes.join(".version"))
        .map_err(|error| format!("{}/.version: {error}", runtimes.display()))?;
    let out = state.join("work").join(format!("swap-{name}"));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let status = std::process::Command::new(bin.join("tilolang"))
        .arg("build")
        .arg("--locked")
        .arg(package)
        .arg("--search")
        .arg(repo.join("apps/tl"))
        .arg("--out")
        .arg(&out)
        .arg("--tilo-runtime")
        .arg(format!("tilo-runtime/{}", version.trim()))
        .stdout(std::process::Stdio::null())
        .status()
        .map_err(|error| format!("could not run {}/tilolang: {error}", bin.display()))?;
    if !status.success() {
        return Err(format!(
            "{} did not build (above); the session runs the build it had",
            package.display()
        ));
    }
    // The build writes the app's package beside those of the packages it uses (Notes'
    // Discussion): each is installed, as the session's start installs them.
    let mut packages: Vec<PathBuf> = std::fs::read_dir(&out)
        .map_err(|error| format!("{}: {error}", out.display()))?
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "tapp")
        })
        .collect();
    packages.sort();
    if packages.is_empty() {
        let _ = std::fs::remove_dir_all(&out);
        return Err(format!(
            "tilolang build produced no .tapp packages for {}",
            package.display()
        ));
    }
    // The session's system store, beside its app store, lists the publisher the session's apps are
    // signed by as the system's own, as the session's start reads it: a swapped Settings holds
    // what the system's own Settings may.
    let system = store
        .parent()
        .map(|state| state.join("system"))
        .filter(|system| system.join("system-app-publishers").is_file());
    for package in &packages {
        let mut install = std::process::Command::new(bin.join("app"));
        match &system {
            Some(system) => install.env("TILO_APPS_SYSTEM_DIR", system),
            None => install.env_remove("TILO_APPS_SYSTEM_DIR"),
        };
        let status = install
            .env("TILO_RUNTIME_BUNDLE_DIR", &runtimes)
            .arg("--offline-store")
            .arg(&store)
            .arg("install")
            .arg(package)
            .args(["--allow-self-signed", "--force", "--ignore-missing-runtime"])
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|error| format!("could not run {}/app: {error}", bin.display()))?;
        if !status.success() {
            return Err(format!(
                "{} was not installed (above); the session runs the build it had",
                package.display()
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&out);
    Ok(())
}

/// The programs the session keeps running that it restarts alone (nested-session.sh's
/// `program_start`): an edit to one of them restarts that one, and the daemon the shell it
/// serves, whose link a new daemon does not hold.
const RESTARTED_ALONE: &[&str] = &[
    "tilo-runtime",
    "tilo-session",
    "tilo-model-gateway",
    "tilo-ush",
    // The session's own service child, which the session starts again when it ends.
    "tilo-audio",
    // The workspace's file daemon, with the shell that records it as its files endpoint and
    // starts the cloud accounts' one.
    "fs",
];

/// The programs of the session's build that run for one use and end (a launch, an install, a
/// command): the next use runs the one put in place, and nothing restarts.
const RUN_PER_USE: &[&str] = &[
    "tilo-launcher",
    "app",
    "tilo-app-package",
    "tilo-runtime-bundle",
    "tilo-control",
    "tilo",
    "tilolang",
    "tilolang-std",
    "tilo-unlock-helper",
    "projector-stand-in",
    "fake-model-providers",
    "mail-stand-in",
    "icloud-double",
];

/// The longest a program restarted alone has to answer again.
const RESTARTS_WITHIN: Duration = Duration::from_secs(120);

/// The program `name` built again as the session's build builds it, put in place in that build,
/// and started again on it: alone where the session restarts it alone, with the whole session
/// otherwise.
fn swap_program(repo: &Path, state: &Path, ready: &Path, name: &str) -> Result<(), String> {
    eprintln!("==> building {name}");
    let status = crate::bash()
        .arg(repo.join("dist/dev/nested-session-build.sh"))
        .arg("--program")
        .arg(name)
        .arg(session::build_dir(repo))
        .status()
        .map_err(|error| error.to_string())?;
    if !status.success() {
        return Err(format!(
            "{name} was not built (above); the session runs the build it had"
        ));
    }
    if RUN_PER_USE.contains(&name) {
        eprintln!("==> {name} is in place: its next use runs it");
        return Ok(());
    }
    if RESTARTED_ALONE.contains(&name) {
        return restart_alone(state, ready, name);
    }
    let _ = std::fs::remove_file(ready);
    std::fs::write(state.join(RESTART_FILE), name).map_err(|error| error.to_string())?;
    let began = Instant::now();
    while !ready.is_file() {
        if began.elapsed() > Duration::from_secs(600) {
            return Err(format!(
                "the session did not answer again within {}; see {}/logs/session.log",
                seconds(began.elapsed()),
                state.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Have the session restart `name` alone (nested-session.sh's `restart_program`): the program is
/// named in `STATE/restart-program`, the session's script is signalled, and the script removes the
/// file once the program answers again.
fn restart_alone(state: &Path, ready: &Path, name: &str) -> Result<(), String> {
    let text =
        std::fs::read_to_string(ready).map_err(|error| format!("{}: {error}", ready.display()))?;
    let pid = json::number_field(&text, "pid")
        .ok_or("the session's ready file names no pid: start it again with `cargo headless &`")?;
    let request = state.join("restart-program");
    let failed = state.join("restart-program.failed");
    let _ = std::fs::remove_file(&failed);
    std::fs::write(&request, name).map_err(|error| format!("{}: {error}", request.display()))?;
    let status = std::process::Command::new("kill")
        .args(["-USR1", &pid.to_string()])
        .status()
        .map_err(|error| format!("kill: {error}"))?;
    if !status.success() {
        let _ = std::fs::remove_file(&request);
        return Err(format!(
            "the session (pid {pid}) has stopped: start it again with `cargo headless &`"
        ));
    }
    let began = Instant::now();
    while request.exists() {
        if began.elapsed() > RESTARTS_WITHIN {
            let _ = std::fs::remove_file(&request);
            return Err(format!(
                "{name} did not answer again within {}; see {}/logs",
                seconds(RESTARTS_WITHIN),
                state.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if let Ok(why) = std::fs::read_to_string(&failed) {
        return Err(why.trim().to_owned());
    }
    eprintln!("==> restarted {name} alone in {}", seconds(began.elapsed()));
    Ok(())
}
