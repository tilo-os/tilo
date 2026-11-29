//! `cargo headless swap NAME`: an edit brought into the headless session this checkout runs.
//!
//! A tilolang app (`apps/tl/NAME`) is compiled against the session's runtime and handed to it by
//! `tilolang dev --once`, which the open app takes over with its state: seconds. Anything else is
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
        swap_app(&repo, &text, &ready, &name)?;
    } else {
        swap_program(&repo, &state, &ready, &name)?;
    }
    eprintln!("==> swapped {name} in {}", seconds(began.elapsed()));
    Ok(ExitCode::SUCCESS)
}

/// The tilolang app `name`, compiled and delivered to the session once.
fn swap_app(repo: &Path, ready_text: &str, ready: &Path, name: &str) -> Result<(), String> {
    let bin = PathBuf::from(json::string_field(ready_text, "bin").unwrap_or_default());
    let status = std::process::Command::new(bin.join("tilolang"))
        .arg("dev")
        .arg(repo.join("apps/tl").join(name))
        .arg("--search")
        .arg(repo.join("apps/tl"))
        .arg("--session")
        .arg(ready)
        .arg("--repo")
        .arg(repo)
        .arg("--once")
        .status()
        .map_err(|error| format!("could not run {}/tilolang: {error}", bin.display()))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "apps/tl/{name} was not swapped in (above); the session runs the build it had"
        ))
    }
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
