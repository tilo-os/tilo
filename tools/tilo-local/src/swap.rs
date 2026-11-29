//! `cargo headless swap NAME`: an edit brought into the headless session this checkout runs.
//!
//! A tilolang app (`apps/tl/NAME`) is built against the session's runtime and installed into its
//! app store, which the open app takes over with its state: seconds. Anything else is
//! a program of the session's build: the build is made again (on t where t is at hand, only what
//! the edit reaches compiling), and the session's runner (`cargo headless`) starts the session
//! again on it, its state kept.

use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

use crate::session::{self, APPS_FILE, HEADLESS_STATE, READY_FILE, RESTART_FILE};
use crate::{json, repo_root, seconds, target_dir};

const HELP: &str = "\
cargo headless swap NAME [--state DIR]: bring an edit into the running headless session.

  NAME a tilolang app (apps/tl/NAME): compiled and taken over by its open window,
       its state kept, in seconds
  NAME anything else, a program of the session's build (tilo-session,
       tilo-launcher, tilo-runtime, ...): the session's build is made again (on t,
       only what the edit reaches compiling) and the session starts again on it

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
    if repo.join("apps/tl").join(&name).join("app.tl").is_file() {
        swap_app(&repo, &state, &text, &name)?;
    } else {
        swap_program(&repo, &state, &ready, &name)?;
    }
    eprintln!("==> swapped {name} in {}", seconds(began.elapsed()));
    Ok(ExitCode::SUCCESS)
}

/// The tilolang app `name`, built into its signed package against the session's runtime and
/// installed into the session's app store, as the session's start installs it: a development
/// session's daemon follows that store and hands the new build to the app's open windows.
fn swap_app(repo: &Path, state: &Path, ready_text: &str, name: &str) -> Result<(), String> {
    let field = |key: &str| PathBuf::from(json::string_field(ready_text, key).unwrap_or_default());
    let (bin, store) = (field("bin"), field("store"));
    let runtimes = store.join("runtimes");
    let version = std::fs::read_to_string(runtimes.join(".version"))
        .map_err(|error| format!("{}/.version: {error}", runtimes.display()))?;
    let out = state.join("work").join(format!("swap-{name}"));
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).map_err(|error| format!("{}: {error}", out.display()))?;
    let status = std::process::Command::new(bin.join("tilolang"))
        .arg("build")
        .arg("--locked")
        .arg(repo.join("apps/tl").join(name))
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
            "apps/tl/{name} did not build (above); the session runs the build it had"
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
    for package in &packages {
        let status = std::process::Command::new(bin.join("tilo-install"))
            .env_remove("TILO_APPS_SYSTEM_DIR")
            .env("TILO_RUNTIME_BUNDLE_DIR", &runtimes)
            .arg("--offline-store")
            .arg(&store)
            .arg("install")
            .arg(package)
            .args(["--allow-self-signed", "--force", "--ignore-missing-runtime"])
            .stdout(std::process::Stdio::null())
            .status()
            .map_err(|error| format!("could not run {}/tilo-install: {error}", bin.display()))?;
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

/// The session's build made again with `name` in it, and the session started again on it.
fn swap_program(repo: &Path, state: &Path, ready: &Path, name: &str) -> Result<(), String> {
    let staged = session::build_dir(repo);
    let mut build = crate::bash();
    build.arg(repo.join("dist/dev/nested-session-build.sh"));
    if let Ok(apps) = std::fs::read_to_string(state.join(APPS_FILE))
        && !apps.trim().is_empty()
        && std::env::var_os("TILO_NESTED_APPS").is_none()
    {
        build.env("TILO_NESTED_APPS", apps.trim());
    }
    eprintln!("==> rebuilding the session's build for {name}");
    let status = build.status().map_err(|error| error.to_string())?;
    if !status.success() {
        return Err("the session's build failed (above); the session runs the build it had".into());
    }
    if !staged.join("bin").join(name).is_file() && !staged.join("thin-app").join(name).is_file() {
        let mut programs: Vec<String> = std::fs::read_dir(staged.join("bin"))
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        programs.sort();
        return Err(format!(
            "{name} is neither an app under apps/tl nor a program of the session's build ({})",
            programs.join(", ")
        ));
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
