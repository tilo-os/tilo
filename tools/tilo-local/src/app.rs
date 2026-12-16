//! `cargo app`: open ONE standalone native Tilo app window on your desktop (no nested Tilo OS
//! shell), or picture an app headlessly (`cargo app shot`).
//!
//! For a tilolang app (`apps/tl/<name>` or a package directory), this prepares the app's signed
//! package and runtime bundle in a private state directory (reusing `dist/dev/nested-session.sh
//! --prepare-only`), starts or reuses a standalone `tilo-runtime` daemon with the host's Wayland
//! display preserved (and no `tilo-session` compositor), and launches the app through `tilo open`
//! so it opens as one native window connected to a real CRDT workspace.
//!
//! For a plain Rust app (`apps/<name>` with a `Cargo.toml` and no `app.tl`), `cargo app <name>`
//! runs `cargo run --locked -p <package>` directly unless `--state` or `--connect` is passed.

use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::process::CommandExt as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use crate::{bash, repo_root, seconds, session, state_home, target_dir};

const HELP: &str = "\
cargo app: open ONE standalone native app window (no nested Tilo OS shell), or
take headless screenshots of an app.

Usage:
  cargo app <APP> [OPTIONS]          open one standalone native window of APP
  cargo app shot <APP> [OPTIONS]     render headless PNGs of APP's scenarios
  cargo app --stop [--state DIR]     stop the standalone dev daemon

APP may be a short name (notes, tasks, files, calendar, calculator, shell), a
directory path (apps/tl/notes, apps/calculator, examples/rust-tally), or a
package id (so.tilo.notes).

Options for `cargo app <APP>`:
  --state DIR         state directory (default: $XDG_STATE_HOME/tilo-app-dev)
  --connect           open APP against the daemon already named by
                      TILO_RUNTIME_PROFILE or XDG_RUNTIME_DIR
  --no-build          reuse the last build in target/nested-session as it is
  --fresh             discard the state's person and workspaces and start fresh
  --stop              stop the standalone dev daemon for --state and exit

Options for `cargo app shot <APP>`:
  --scenario NAME     picture only this scenario
  --viewport WxH      picture at this size (repeatable; default 390x844, 1280x800)
  --theme NAME        theme name (repeatable; default stock light and dark)
  -o, --output DIR    output directory (default: <APP>/target/shots)

Examples:
  cargo app notes                              # one native Notes window, no nested shell
  cargo app notes --no-build                   # instant reopen using staged build
  cargo app notes --connect                    # open in your current daemon's workspace
  cargo app shot notes --viewport 1280x800     # headless dark & light PNGs
  cargo app shot shell --scenario \"the default shell\" --viewport 1280x800
  cargo app --stop                             # stop the standalone dev daemon
";

const PID_FILE: &str = "daemon.pid";
const LOG_FILE: &str = "logs/app-daemon.log";
const STATUS_LINE: &str = r#"{"native":"status"}"#;
const STARTING: Duration = Duration::from_mins(2);
const ASKING: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, PartialEq, Eq)]
enum AppTarget {
    Tilolang {
        dir: PathBuf,
        apps_arg: String,
        app_id: String,
    },
    Rust {
        dir: PathBuf,
        package: String,
    },
    PackageId(String),
}

pub fn main(args: Vec<String>) -> Result<ExitCode, String> {
    if args.is_empty()
        || matches!(
            args.first().map(String::as_str),
            Some("-h" | "--help" | "help")
        )
    {
        print!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    if let Some((first, rest)) = args.split_first()
        && first == "shot"
    {
        return shot(rest);
    }
    open(args)
}

#[allow(
    clippy::too_many_lines,
    reason = "CLI argument parsing and standalone daemon/window launch stay together"
)]
fn open(args: Vec<String>) -> Result<ExitCode, String> {
    let mut app_arg: Option<String> = None;
    let mut state = state_home("tilo-app-dev");
    let mut state_given = false;
    let mut connect = false;
    let mut build = true;
    let mut fresh = false;
    let mut stop_only = false;

    let mut iter = args.into_iter();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print!("{HELP}");
                return Ok(ExitCode::SUCCESS);
            }
            "--state" => {
                let dir = iter
                    .next()
                    .ok_or("--state needs a directory (cargo app --help)")?;
                state = PathBuf::from(dir);
                state_given = true;
            }
            "--connect" => connect = true,
            "--no-build" => build = false,
            "--fresh" => fresh = true,
            "--stop" => stop_only = true,
            other if other.starts_with('-') => {
                return Err(format!("unknown option {other} (cargo app --help)"));
            }
            other => {
                if app_arg.is_some() {
                    return Err(format!(
                        "unexpected argument {other}: pass one app name or path (cargo app --help)"
                    ));
                }
                app_arg = Some(other.to_owned());
            }
        }
    }

    if !state.is_absolute() {
        let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
        state = cwd.join(&state);
    }

    if stop_only {
        stop_daemon(&state);
        return Ok(ExitCode::SUCCESS);
    }

    let app_name = app_arg.ok_or("missing APP (cargo app --help)")?;
    let repo = repo_root()?;
    let target = resolve_app(&repo, &app_name)?;

    if let AppTarget::Rust { package, .. } = &target
        && !connect
        && !state_given
    {
        eprintln!("==> cargo run --locked -p {package}");
        let status = Command::new("cargo")
            .current_dir(&repo)
            .args(["run", "--locked", "-p", package])
            .status()
            .map_err(|error| format!("cargo: {error}"))?;
        return Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from));
    }

    let began = Instant::now();
    let bin = session::build_dir(&repo).join("bin");

    if connect {
        let app_id = match &target {
            AppTarget::Tilolang { app_id, .. } => app_id.as_str(),
            AppTarget::Rust { package, .. } => package.as_str(),
            AppTarget::PackageId(id) => id.as_str(),
        };
        let tilo = bin.join("tilo");
        let tilo = if tilo.is_file() {
            tilo
        } else {
            target_dir(&repo).join("debug/tilo")
        };
        if !tilo.is_file() {
            return Err(format!(
                "no `tilo` binary in {} or target/debug (build with `cargo build --locked -p tilo-cli --bin tilo`)",
                bin.display()
            ));
        }
        let status = Command::new(&tilo)
            .args(["open", app_id])
            .status()
            .map_err(|error| format!("{}: {error}", tilo.display()))?;
        return if status.success() {
            Ok(ExitCode::SUCCESS)
        } else {
            Err(format!("`tilo open {app_id}` exited with {status}"))
        };
    }

    let (requested_apps, app_id) = match &target {
        AppTarget::Tilolang {
            apps_arg, app_id, ..
        } => (apps_arg.as_str(), app_id.as_str()),
        AppTarget::Rust { package, .. } => (package.as_str(), package.as_str()),
        AppTarget::PackageId(id) => ("", id.as_str()),
    };

    if fresh {
        stop_daemon(&state);
        unmount_state_fuse(&state);
        let _ = fs::remove_dir_all(&state);
    }

    // Prepare the app store, runtime bundle, trusted publishers and signed app package
    // through the one script that owns them (`dist/dev/nested-session.sh --prepare-only`).
    prepare_store(&repo, &state, requested_apps, build)?;

    let runtime = app_runtime_dir(&state);
    let socket = runtime.join("tilo/native.sock");
    let daemon_was_up = answers(&socket);
    if !daemon_was_up {
        start_local_daemon(&repo, &bin, &state, &runtime)?;
    }

    eprintln!("==> opening {app_id} as a standalone window");
    let mut open = if requested_apps.is_empty() {
        let mut command = Command::new(bin.join("tilo"));
        command.args(["open", app_id]);
        command
    } else {
        session::open_prepared(&bin, app_id)
    };
    let status = open
        .env("XDG_RUNTIME_DIR", &runtime)
        .env("TILO_IDENTITY_ROOT", state.join("identity"))
        .env_remove("TILO_TEST_CONTROL")
        .status()
        .map_err(|error| format!("{}: {error}", bin.join("tilo").display()))?;
    if !status.success() {
        return Err(format!(
            "`tilo open {app_id}` failed ({status}); daemon log: {}",
            state.join(LOG_FILE).display()
        ));
    }

    let stop_cmd = if state == state_home("tilo-app-dev") {
        "cargo app --stop".to_owned()
    } else {
        format!("cargo app --stop --state '{}'", state.display())
    };
    eprint!(
        "\n==> {app_id} opened as a standalone window ({}).\n\
         \x20   daemon:  {} ({})\n\
         \x20   log:     {}\n\
         \x20   CLI:     XDG_RUNTIME_DIR={} TILO_IDENTITY_ROOT={} {}/tilo ls\n\
         \x20   stop:    {stop_cmd}\n\n",
        seconds(began.elapsed()),
        if daemon_was_up { "reused" } else { "started" },
        state.display(),
        state.join(LOG_FILE).display(),
        runtime.display(),
        state.join("identity").display(),
        bin.display(),
    );
    Ok(ExitCode::SUCCESS)
}

fn shot(args: &[String]) -> Result<ExitCode, String> {
    let Some((first, rest)) = args.split_first() else {
        print!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    };
    if matches!(first.as_str(), "-h" | "--help" | "help") {
        print!("{HELP}");
        return Ok(ExitCode::SUCCESS);
    }
    let repo = repo_root()?;
    let target = resolve_app(&repo, first)?;
    let dir = match target {
        AppTarget::Tilolang { dir, .. } | AppTarget::Rust { dir, .. } => dir,
        AppTarget::PackageId(id) => {
            return Err(format!(
                "cannot picture package id `{id}` without a directory; pass the app name or path"
            ));
        }
    };
    let tilolang = find_or_build_tilolang(&repo)?;
    let status = Command::new(&tilolang)
        .arg("shot")
        .arg(&dir)
        .args(rest)
        .status()
        .map_err(|error| format!("{}: {error}", tilolang.display()))?;
    Ok(status
        .code()
        .and_then(|code| u8::try_from(code).ok())
        .map_or(ExitCode::FAILURE, ExitCode::from))
}

fn find_or_build_tilolang(repo: &Path) -> Result<PathBuf, String> {
    let candidates = [
        session::build_dir(repo).join("bin/tilolang"),
        target_dir(repo).join("lounge-local/tilolang"),
        target_dir(repo).join("debug/tilolang"),
    ];
    for candidate in &candidates {
        if candidate.is_file() {
            return Ok(candidate.clone());
        }
    }
    eprintln!("==> building tilolang");
    let status = Command::new("cargo")
        .current_dir(repo)
        .args([
            "build",
            "--locked",
            "-p",
            "tilolang-cli",
            "--bin",
            "tilolang",
        ])
        .status()
        .map_err(|error| format!("cargo: {error}"))?;
    if !status.success() {
        return Err("building tilolang failed".into());
    }
    Ok(target_dir(repo).join("debug/tilolang"))
}

fn resolve_app(repo: &Path, name: &str) -> Result<AppTarget, String> {
    let direct = Path::new(name);
    let candidate = if direct.is_dir() {
        Some(
            direct
                .canonicalize()
                .unwrap_or_else(|_| direct.to_path_buf()),
        )
    } else if repo.join(name).is_dir() {
        Some(repo.join(name))
    } else if repo.join("apps/tl").join(name).is_dir() {
        Some(repo.join("apps/tl").join(name))
    } else if repo.join("apps").join(name).is_dir() {
        Some(repo.join("apps").join(name))
    } else {
        None
    };

    let Some(dir) = candidate else {
        if name.contains('.') {
            return Ok(AppTarget::PackageId(name.to_owned()));
        }
        return Err(format!(
            "no app `{name}` found under apps/tl/ or apps/ (pass a directory path or package id)"
        ));
    };

    if dir.join("app.tl").is_file() {
        let app_id = crate::read_tl_app_id(&dir).unwrap_or_else(|| name.to_owned());
        let apps_arg = if let Ok(rel) = dir.strip_prefix(repo.join("apps/tl")) {
            rel.display().to_string()
        } else {
            dir.display().to_string()
        };
        return Ok(AppTarget::Tilolang {
            dir,
            apps_arg,
            app_id,
        });
    }

    if dir.join("Cargo.toml").is_file() {
        let package = read_cargo_package_name(&dir).unwrap_or_else(|| name.to_owned());
        return Ok(AppTarget::Rust { dir, package });
    }

    Err(format!(
        "{} has neither app.tl nor Cargo.toml",
        dir.display()
    ))
}

fn read_cargo_package_name(dir: &Path) -> Option<String> {
    let manifest = fs::read_to_string(dir.join("Cargo.toml")).ok()?;
    let mut in_package = false;
    for line in manifest.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_package = trimmed == "[package]";
            continue;
        }
        if in_package
            && let Some(rest) = trimmed.strip_prefix("name")
            && let Some((_, val)) = rest.split_once('=')
        {
            let value = val.split('#').next().unwrap_or(val).trim();
            let unquoted = value
                .strip_prefix('"')
                .and_then(|s| s.strip_suffix('"'))
                .or_else(|| value.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
                .unwrap_or(value);
            if !unquoted.is_empty() {
                return Some(unquoted.to_owned());
            }
        }
    }
    None
}

fn prepare_store(repo: &Path, state: &Path, apps_arg: &str, build: bool) -> Result<(), String> {
    let mut cmd = bash();
    cmd.arg(repo.join("dist/dev/nested-session.sh"))
        .arg("--prepare-only")
        .arg("--state")
        .arg(state)
        .arg("--apps")
        .arg(apps_arg);
    if !build {
        cmd.arg("--no-build");
    }
    if !apps_arg.is_empty() && std::env::var_os("TILO_NESTED_APPS").is_none() {
        cmd.env("TILO_NESTED_APPS", apps_arg);
    }
    let status = cmd
        .status()
        .map_err(|error| format!("dist/dev/nested-session.sh: {error}"))?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "preparing the standalone app store failed ({status})"
        ))
    }
}

fn app_runtime_dir(state: &Path) -> PathBuf {
    let uid = fs::metadata("/proc/self").map_or(0, |meta| meta.uid());
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute() && dir.is_dir())
        .or_else(|| {
            let run = PathBuf::from(format!("/run/user/{uid}"));
            run.is_dir().then_some(run)
        })
        .unwrap_or_else(std::env::temp_dir);
    let hash = crate::fnv1a_path(state);
    base.join(format!("tilo-app-{hash:012x}"))
}

fn resolve_host_wayland_display() -> Option<PathBuf> {
    let display = std::env::var_os("WAYLAND_DISPLAY")?;
    let path = PathBuf::from(&display);
    if path.is_absolute() {
        return path.exists().then_some(path);
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
    let resolved = PathBuf::from(runtime).join(path);
    resolved.exists().then_some(resolved)
}

fn start_local_daemon(repo: &Path, bin: &Path, state: &Path, runtime: &Path) -> Result<(), String> {
    let daemon_bin = bin.join("tilo-runtime");
    if !daemon_bin.is_file() {
        return Err(format!(
            "no {} (run without --no-build)",
            daemon_bin.display()
        ));
    }

    unmount_state_fuse(state);
    fs::create_dir_all(state.join("logs")).map_err(|error| error.to_string())?;
    crate::daemon::private_dir(&runtime.join("tilo"))?;
    let socket = runtime.join("tilo/native.sock");
    let _ = fs::remove_file(&socket);

    let log_path = state.join(LOG_FILE);
    let mut log = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|error| format!("{}: {error}", log_path.display()))?;
    writeln!(
        log,
        "\n==> starting standalone tilo-runtime for {}",
        state.display()
    )
    .map_err(|error| error.to_string())?;
    let stderr_log = log.try_clone().map_err(|error| error.to_string())?;

    let mut path_env = bin.as_os_str().to_os_string();
    if let Some(existing) = std::env::var_os("PATH") {
        path_env.push(":");
        path_env.push(existing);
    }

    let mut cmd = Command::new(&daemon_bin);
    cmd.env("PATH", path_env)
        .env("HOME", state.join("home"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("TILO_LOCAL_APPS", "1")
        // With no filesystem daemon, this profile serves its own document media.
        .env("TILO_FS_BLOB_SOCKET", runtime.join("tilo/blobs.sock"))
        .env("XDG_DATA_HOME", state.join("data"))
        .env("XDG_CONFIG_HOME", state.join("config"))
        .env("XDG_STATE_HOME", state.join("state"))
        .env("XDG_CACHE_HOME", state.join("cache"))
        .env("TILO_IDENTITY_ROOT", state.join("identity"))
        .env("TILO_APPS_DATA_DIR", state.join("apps"))
        .env("TILO_APPS_SYSTEM_DIR", state.join("system"))
        .env("TILO_RUNTIME_BUNDLE_DIR", state.join("apps/runtimes"))
        .env(
            "TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE",
            state.join("keys/runtime-publishers.txt"),
        )
        .env("TILO_LAUNCHER_BIN", bin.join("tilo-launcher"))
        .env("TILO_SEALED_SECRETS_DIR", state.join("secrets"))
        .env(
            "TILO_SYSTEM_INTERFACES",
            repo.join("os/usr/share/tilo/system-interfaces.toml"),
        )
        .env_remove("TILO_RUNTIME_PROFILE")
        .env_remove("TILO_TEST_CONTROL")
        .stdin(Stdio::null())
        .stdout(Stdio::from(log))
        .stderr(Stdio::from(stderr_log))
        .process_group(0);

    if let Some(wayland) = resolve_host_wayland_display() {
        cmd.env("WAYLAND_DISPLAY", wayland);
    }

    let mut child = cmd
        .spawn()
        .map_err(|error| format!("could not start {}: {error}", daemon_bin.display()))?;
    fs::write(state.join(PID_FILE), format!("{}\n", child.id()))
        .map_err(|error| error.to_string())?;

    wait_for_socket(&socket, &mut child, &log_path)?;

    // Found the throwaway person on first start (idempotent when already founded).
    let found = Command::new(&daemon_bin)
        .arg("--found-person")
        .env("HOME", state.join("home"))
        .env("XDG_RUNTIME_DIR", runtime)
        .env("XDG_DATA_HOME", state.join("data"))
        .env("XDG_CONFIG_HOME", state.join("config"))
        .env("XDG_STATE_HOME", state.join("state"))
        .env("XDG_CACHE_HOME", state.join("cache"))
        .env("TILO_IDENTITY_ROOT", state.join("identity"))
        .env("TILO_SEALED_SECRETS_DIR", state.join("secrets"))
        .env_remove("TILO_RUNTIME_PROFILE")
        .env_remove("WAYLAND_DISPLAY")
        .env_remove("DISPLAY")
        .output()
        .map_err(|error| format!("tilo-runtime --found-person: {error}"))?;
    if !found.status.success() {
        let stderr = String::from_utf8_lossy(&found.stderr);
        if !stderr.contains("already") {
            return Err(format!(
                "the standalone daemon could not found a person: {} (see {})",
                stderr.trim(),
                log_path.display()
            ));
        }
    }
    Ok(())
}

fn wait_for_socket(socket: &Path, child: &mut Child, log_path: &Path) -> Result<(), String> {
    let began = Instant::now();
    loop {
        if answers(socket) {
            return Ok(());
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!(
                "the standalone daemon ended as it started ({status}); see {}",
                log_path.display()
            ));
        }
        if began.elapsed() > STARTING {
            return Err(format!(
                "the standalone daemon did not answer on {} within {}; see {}",
                socket.display(),
                seconds(STARTING),
                log_path.display()
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn answers(socket: &Path) -> bool {
    let Ok(mut stream) = tilo_socket::connect(socket) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(ASKING));
    let _ = stream.set_write_timeout(Some(ASKING));
    if writeln!(stream, "{STATUS_LINE}").is_err() {
        return false;
    }
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer).is_ok() && !answer.trim().is_empty()
}

fn stop_daemon(state: &Path) {
    let pidfile = state.join(PID_FILE);
    if let Ok(text) = fs::read_to_string(&pidfile)
        && let Ok(pid) = text.trim().parse::<u32>()
    {
        let _ = Command::new("kill")
            .args(["-TERM", "--", &format!("-{pid}")])
            .status();
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = fs::remove_file(&pidfile);
    unmount_state_fuse(state);
    let runtime = app_runtime_dir(state);
    let _ = fs::remove_file(runtime.join("tilo/native.sock"));
    eprintln!("==> stopped standalone app daemon ({})", state.display());
}

fn unmount_state_fuse(state: &Path) {
    let tilo_dir = state.join("home/Tilo");
    if let Ok(entries) = fs::read_dir(&tilo_dir) {
        for entry in entries.flatten() {
            let _ = Command::new("fusermount3")
                .args(["-uz"])
                .arg(entry.path())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
    let mount = state.join("state/tilo/files/mount");
    if mount.exists() {
        let _ = Command::new("fusermount3")
            .args(["-uz"])
            .arg(&mount)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::{AppTarget, resolve_app};

    #[test]
    fn resolves_tilolang_and_rust_apps() {
        let root = std::env::temp_dir().join(format!("tilo-local-app-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("apps/tl/notes")).unwrap();
        std::fs::write(
            root.join("apps/tl/notes/app.tl"),
            "app so.tilo.notes \"Notes\" (\n)\n",
        )
        .unwrap();
        std::fs::create_dir_all(root.join("apps/calculator")).unwrap();
        std::fs::write(
            root.join("apps/calculator/Cargo.toml"),
            "[package]\nname = \"calculator\"\n",
        )
        .unwrap();

        assert_eq!(
            resolve_app(&root, "notes").unwrap(),
            AppTarget::Tilolang {
                dir: root.join("apps/tl/notes"),
                apps_arg: "notes".into(),
                app_id: "so.tilo.notes".into(),
            }
        );
        assert_eq!(
            resolve_app(&root, "calculator").unwrap(),
            AppTarget::Rust {
                dir: root.join("apps/calculator"),
                package: "calculator".into(),
            }
        );
        assert_eq!(
            resolve_app(&root, "so.tilo.custom").unwrap(),
            AppTarget::PackageId("so.tilo.custom".into())
        );

        let _ = std::fs::remove_dir_all(&root);
    }
}
