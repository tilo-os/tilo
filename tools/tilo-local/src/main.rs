//! `tilo-local`: one command for each way to run Tilo from a checkout. The workspace's Cargo
//! aliases (`.cargo/config.toml`) are the way in: `cargo desktop`, `cargo headless`, `cargo daemon`,
//! `cargo web`.
//!
//! Each command drives the path that already exists for it and adds nothing beside it: the
//! development session (`dist/dev/nested-session.sh`) for the desktop and the headless runtime, the
//! device daemon over a profile of its own for the command line and agents, and the web bundle's
//! build and local hosting stack for the web entry. What this adds is the choice of options, a line
//! saying where the running thing is and how to reach it, and `--check`: a smoke test that starts
//! it, asks it something, and stops it.

mod app;
mod check;
mod daemon;
mod json;
mod session;
mod shell;
mod swap;
mod web;

use std::path::{Path, PathBuf};
use std::process::ExitCode;

const HELP: &str = "\
Run Tilo from this checkout, one command each.

  cargo app <APP> [OPTIONS]  one standalone native app window (no nested shell), or `shot`
  cargo headless [OPTIONS]   the session and its apps with no window, for agents and tests
  cargo shell [OPTIONS]      the tilolang shell headlessly, with apps seeded and screenshots
  cargo desktop [OPTIONS]    the Tilo desktop in a window on the desktop you are using
  cargo daemon [OPTIONS]     a device daemon in the background, over a profile of its own
  cargo web [OPTIONS]        build and serve the web frontend directly on loopback

Each command takes --help for its options, and --check (desktop, headless, daemon,
web) to start it, ask it something, stop it and say whether it worked.

Nothing here touches the session you are logged in to: every command gets its
own runtime directory, state directory and identity, and never touches your
live tilo-peer daemon, session bus, system bus, systemd or logind.
";

fn main() -> ExitCode {
    let mut args = undoubled(std::env::args().skip(1).collect());
    if args.is_empty() {
        print!("{HELP}");
        return ExitCode::SUCCESS;
    }
    let command = args.remove(0);
    let ran = match command.as_str() {
        "app" => app::main(args),
        "shell" => shell::main(args),
        "desktop" => session::main(session::Mode::Desktop, args),
        "headless" => session::main(session::Mode::Headless, args),
        "daemon" => daemon::main(args),
        "web" => web::main(&args),
        "help" | "-h" | "--help" => {
            print!("{HELP}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!(
            "no command {other}: the commands are app, shell, desktop, headless, daemon and web \
             (cargo local --help)"
        )),
    };
    ran.unwrap_or_else(|error| {
        eprintln!("tilo-local: {error}");
        ExitCode::FAILURE
    })
}

/// What `cargo run` hands this launcher through its aliases (`.cargo/config.toml`), once. Cargo
/// joins the arrays of every config file above the working directory, so in a worktree inside
/// another checkout an alias arrives twice over: `cargo headless --check` runs this with
/// `headless run --locked --quiet --package tilo-local -- headless --check`. The repeat is dropped.
fn undoubled(mut args: Vec<String>) -> Vec<String> {
    const ALIAS: [&str; 6] = [
        "run",
        "--locked",
        "--quiet",
        "--package",
        "tilo-local",
        "--",
    ];
    let leads = |args: &[String]| args.iter().take(ALIAS.len()).eq(ALIAS.iter());
    // `cargo local`'s own alias names no command: the repeat is the whole alias.
    while leads(&args) {
        args.drain(..ALIAS.len());
    }
    // A command's alias ends in the command, so the repeat is the alias and the command again.
    if args.is_empty() {
        return args;
    }
    let command = args.remove(0);
    while leads(&args) && args.get(ALIAS.len()) == Some(&command) {
        args.drain(..=ALIAS.len());
    }
    args.insert(0, command);
    args
}

/// A shell for one of the checkout's scripts. `cargo run` hands what it runs the path of the
/// real cargo as `CARGO`, and the scripts build with `${CARGO:-cargo}`: inherited, it would
/// skip the `cargo` on PATH a person chose (a front end that compiles on a builder) and build
/// on this machine instead. The scripts get the `cargo` the person's own shell would run.
pub(crate) fn bash() -> std::process::Command {
    let mut command = std::process::Command::new("bash");
    command.env_remove("CARGO");
    command
}

/// The checkout this runs in: the nearest directory above the working directory holding the
/// workspace `tilo-runtime` crate, else the one this launcher was built from.
fn repo_root() -> Result<PathBuf, String> {
    let marker = Path::new("crates/core/tilo-runtime/Cargo.toml");
    if let Ok(cwd) = std::env::current_dir() {
        for dir in cwd.ancestors() {
            if dir.join(marker).is_file() {
                return Ok(dir.to_path_buf());
            }
        }
    }
    let built = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    if built.join(marker).is_file() {
        return built
            .canonicalize()
            .map_err(|error| format!("{}: {error}", built.display()));
    }
    Err(
        "run this inside a Tilo checkout (no crates/core/tilo-runtime/Cargo.toml above here)"
            .into(),
    )
}

/// Cargo's target directory for this checkout, as the build scripts pick it.
fn target_dir(repo: &Path) -> PathBuf {
    std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .map_or_else(|| repo.join("target"), |dir| repo.join(dir))
}

/// FNV-1a 64-bit hash of a path's encoded bytes, for short stable temp/runtime directory names.
pub(crate) fn fnv1a_path(path: &Path) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_os_str().as_encoded_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// Read the declared app id from `<dir>/app.tl` (`app <id> ...`), if present.
pub(crate) fn read_tl_app_id(dir: &Path) -> Option<String> {
    let source = std::fs::read_to_string(dir.join("app.tl")).ok()?;
    source.lines().find_map(|line| {
        let id = line.strip_prefix("app ")?.split_whitespace().next()?;
        Some(id.to_owned())
    })
}

/// The throwaway state a `--check` run keeps under `label`, in the temporary directory rather
/// than the checkout's target directory. A check's target may sit on a mount handed over by a
/// build server, and a device keeps no private state on a filesystem it cannot prove a
/// permission profile for: there no key group is founded and no workspace settles. The name is
/// stable per checkout and label, so a developer's repeated runs reuse what they founded, and
/// two checkouts of one person never share it.
pub(crate) fn check_state(repo: &Path, label: &str) -> PathBuf {
    let hash = fnv1a_path(repo);
    std::env::temp_dir().join(format!("tilo-local-{label}-{hash:016x}"))
}

/// `$XDG_STATE_HOME/NAME`, where the development session keeps its state by default.
fn state_home(name: &str) -> PathBuf {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| Path::new(&home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from(".local/state"));
    base.join(name)
}

/// "12.3s".
fn seconds(elapsed: std::time::Duration) -> String {
    format!("{:.1}s", elapsed.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::undoubled;

    fn words(line: &str) -> Vec<String> {
        line.split_whitespace().map(str::to_owned).collect()
    }

    #[test]
    fn an_alias_joined_twice_reaches_the_command_once() {
        assert_eq!(
            undoubled(words(
                "headless run --locked --quiet --package tilo-local -- headless --check"
            )),
            words("headless --check")
        );
        assert_eq!(
            undoubled(words(
                "run --locked --quiet --package tilo-local -- desktop --fresh"
            )),
            words("desktop --fresh")
        );
        assert_eq!(undoubled(words("daemon --stop")), words("daemon --stop"));
        // A command's own arguments that look like the alias are left alone.
        assert_eq!(
            undoubled(words(
                "headless -- run --locked --quiet --package tilo-local --"
            )),
            words("headless -- run --locked --quiet --package tilo-local --")
        );
    }
}
