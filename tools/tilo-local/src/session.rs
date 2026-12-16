//! `cargo desktop` and `cargo headless`: the development session (`dist/dev/nested-session.sh`),
//! in a window on the desktop this runs on or with no window at all.

use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitCode};
use std::time::{Duration, Instant};

use crate::{check, json, repo_root, seconds, state_home, target_dir};

/// Where `cargo headless` keeps its state by default: the checkout's own target directory, so each
/// worktree (each agent working in one) has a session of its own, and `tilo-control` run in the
/// worktree finds it there (`target/headless/ready.json`).
pub const HEADLESS_STATE: &str = "headless";

/// The file in a session's state its runner writes once it answers, beside any `--ready` file.
pub const READY_FILE: &str = "ready.json";

/// Where nested-session.sh says the session answers, before the apps asked for are open: the
/// session is ready ([`READY_FILE`]) once they are.
const STARTING_FILE: &str = "starting.json";

/// The file `cargo headless swap` leaves in a session's state to have its runner start it again
/// on the build now in the target directory.
pub const RESTART_FILE: &str = "headless-restart";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Desktop,
    Headless,
}

const DESKTOP_HELP: &str = "\
cargo desktop: the Tilo desktop in a window on the desktop you are using.

Builds this checkout's session and apps (only what changed compiles), installs
the apps as signed packages in private state and opens the desktop in a window
of its own (a nested compositor). It has its own runtime directory, its own
session bus and its own state directory, and never reaches your session bus,
the system bus, systemd or logind. Close the window or press Ctrl-C to stop it.

Usage: cargo desktop [OPTIONS] [-- SESSION ARGUMENTS]

Options:
  --apps \"NAME ...\"   apps to install, directory names under apps/ or apps/tl,
                      or a tilolang package's path (examples/rust-tally)
                      (default: every app the session builds; \"\" for none)
  --state DIR         state directory (default: $XDG_STATE_HOME/tilo-nested);
                      the desktop, identity and apps survive restarts there
  --fresh             forget workspaces and open windows; keep identity and apps
  --reset-identity    discard the throwaway identity and its workspaces and
                      mint a new one (see dist/dev/nested-session.sh --help)
  --no-build          run the last build (target/nested-session) as it is
  --software          render on the CPU (lavapipe) and never open the GPU
  --ready FILE        write the session's control socket, runtime and state
                      directories to FILE as JSON once it answers
  --install-tapp FILE, --community SITE, --model-provider SPEC
                      passed to dist/dev/nested-session.sh (see its --help)
  --check             smoke test: start the desktop inside a throwaway headless
                      host desktop, with traps in place of the session bus, the
                      system bus and systemd, confirm its window opened there
                      and nothing reached a trap, then stop. CPU only, no
                      display needed; runs on a build machine.

Environment: TILO_WINIT_SIZE=WxH sizes the window (logical pixels, default
1280x800). Logs: STATE/logs/session.log.

Examples:
  cargo desktop --apps \"notes chat\"
  cargo desktop --no-build --fresh
  cargo desktop --check --apps notes
";

const HEADLESS_HELP: &str = "\
cargo headless: the Tilo session and its apps with no window, for agents,
scripts and tests.

Builds and starts the same session as `cargo desktop`, on an offscreen output
and rendering on the CPU (lavapipe), with its own runtime directory, session
bus and state. It runs in the foreground until Ctrl-C; once it answers it
prints how to reach it: tilo-control (snapshot, list-targets, click, type,
windows) and the action model's frames on its control socket, and the MCP
server.

No one answers a headless session's MCP server, so it is started with an
agent key, STATE/agent.key: an MCP client presenting it (TILO_AGENT_KEY=FILE
tilo-runtime --connect, or tilo mcp) is admitted as an agent of the
session's person without a click. The person's root certifies the key's
grant, which is listed and revoked with their devices.

Usage: cargo headless [OPTIONS] [-- SESSION ARGUMENTS]
       cargo headless swap NAME [--state DIR]

Options:
  --apps \"NAME ...\"   apps to install, directory names under apps/ or apps/tl,
                      or a tilolang package's path (examples/rust-tally)
                      (default: every app the session builds; \"\" for none)
  --state DIR         state directory (default: target/headless in this checkout,
                      so each worktree has its own session; tilo-control run
                      anywhere in the worktree reaches it)
  --fresh             forget workspaces and open windows; keep identity and apps
  --reset-identity    discard the throwaway identity and its workspaces and
                      mint a new one (see dist/dev/nested-session.sh --help)
  --no-build          run the last build (target/nested-session) as it is
  --gpu               render on this machine's GPU instead of the CPU
  --ready FILE        write {control, runtime, state, bin} to FILE as JSON once
                      the session answers: a script waits for this file
                      (STATE/ready.json is always written; a FILE in the
                      checkout outside target/ is an untracked file every
                      build reads, so none is cached across worktrees)
  --install-tapp FILE, --community SITE, --model-provider SPEC
                      passed to dist/dev/nested-session.sh (see its --help)
  --check             smoke test: start it, list its actions through
                      tilo-control, take a snapshot, stop it; fails if any of
                      that fails or anything reached the host's buses

swap NAME brings an edit into the running session: a tilolang app (apps/tl/NAME,
or a package's path) is compiled and taken over by its open window, state kept, in seconds; any other
NAME (a program of the session's build, such as tilo-session or tilo-launcher)
is rebuilt with the session's build (on t where t is at hand) and put in place:
the daemon (with the shell), the shell, the model gateway, the supervisor, the
audio service and the file daemons (with the shell) restart alone, a program run
for each use is simply the next one run, and the session starts again, its state
kept, on any other. A restarted program's own crate is built unoptimised.

tools/dev/headless.sh keeps this session up on a build server between edits and
walks an app's walk steps against it.

The session ends with this command, however it ends.

Environment: TILO_HEADLESS_SIZE=WxH sizes the output (default 1280x800).
Logs: STATE/logs/session.log.

Examples:
  cargo headless --apps notes &   # up once target/headless/ready.json exists
  cargo headless swap notes                      # after editing apps/tl/notes
  cargo headless swap tilo-runtime               # after editing the daemon
  cargo headless --check --apps notes
";

/// The file in a headless session's state its agent key is kept in: the session is started with it
/// (`tilo-session --agent-key`), its person's root certifies a grant for it, and an MCP client
/// presenting it is admitted without anyone answering it.
pub const AGENT_KEY_FILE: &str = "agent.key";

/// What the command line asked for.
pub struct Options {
    pub mode: Mode,
    pub state: PathBuf,
    pub build: bool,
    pub check: bool,
    pub ready: Option<PathBuf>,
    /// The apps asked for (`--apps`), which is also all the build builds.
    pub apps: Option<String>,
    /// Options for nested-session.sh, as it takes them.
    pub script: Vec<String>,
    /// Everything after `--`, for the session itself.
    pub session: Vec<String>,
}

fn parse(mode: Mode, args: Vec<String>) -> Result<Option<Options>, String> {
    let mut options = Options {
        mode,
        state: match mode {
            Mode::Desktop => state_home("tilo-nested"),
            Mode::Headless => target_dir(&repo_root()?).join(HEADLESS_STATE),
        },
        build: true,
        check: false,
        ready: None,
        apps: None,
        script: Vec::new(),
        session: Vec::new(),
    };
    let mut software = mode == Mode::Headless;
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        let mut value = |flag: &str| {
            args.next()
                .ok_or_else(|| format!("{flag} needs a value (see --help)"))
        };
        match arg.as_str() {
            "-h" | "--help" => {
                print!(
                    "{}",
                    match mode {
                        Mode::Desktop => DESKTOP_HELP,
                        Mode::Headless => HEADLESS_HELP,
                    }
                );
                return Ok(None);
            }
            "--state" => options.state = PathBuf::from(value("--state")?),
            "--ready" => options.ready = Some(PathBuf::from(value("--ready")?)),
            "--no-build" => options.build = false,
            "--check" => options.check = true,
            "--software" => software = true,
            "--gpu" if mode == Mode::Headless => software = false,
            "--fresh" => options.script.push("--fresh-desktop".into()),
            "--reset-identity" | "--fresh-desktop" => options.script.push(arg),
            "--apps" => {
                let given = value("--apps")?;
                options.apps = Some(given.clone());
                options.script.extend([arg, given]);
            }
            "--install-tapp" | "--community" | "--model-provider" => {
                let given = value(&arg)?;
                options.script.extend([arg, given]);
            }
            "--" => {
                options.session.extend(args.by_ref());
            }
            other => {
                return Err(format!(
                    "unknown option {other} (cargo {} --help lists them)",
                    match mode {
                        Mode::Desktop => "desktop",
                        Mode::Headless => "headless",
                    }
                ));
            }
        }
    }
    if software {
        options.script.push("--software".into());
    }
    if mode == Mode::Headless {
        options.script.push("--headless".into());
    }
    let cwd = std::env::current_dir().map_err(|error| error.to_string())?;
    options.state = cwd.join(&options.state);
    if let Some(ready) = options.ready.as_mut() {
        *ready = cwd.join(&*ready);
    }
    Ok(Some(options))
}

pub fn main(mode: Mode, args: Vec<String>) -> Result<ExitCode, String> {
    if mode == Mode::Headless && args.first().map(String::as_str) == Some("swap") {
        return crate::swap::main(args.get(1..).unwrap_or_default());
    }
    let Some(options) = parse(mode, args)? else {
        return Ok(ExitCode::SUCCESS);
    };
    let repo = repo_root()?;
    if options.check {
        return check::session(&repo, &options);
    }
    run(&repo, &options)
}

/// Where the session's build lands, as nested-session.sh reads it.
pub fn build_dir(repo: &Path) -> PathBuf {
    std::env::var_os("TILO_NESTED_SESSION_BUILD")
        .map_or_else(|| target_dir(repo).join("nested-session"), PathBuf::from)
}

/// nested-session.sh with `options`, writing its readiness to `ready`.
pub fn script(repo: &Path, options: &Options, ready: &Path, build: bool, first: bool) -> Command {
    let mut command = crate::bash();
    command
        .arg(repo.join("dist/dev/nested-session.sh"))
        .arg("--state")
        .arg(&options.state)
        .arg("--ready")
        .arg(ready)
        // `--reset-identity` and `--fresh-desktop` are one start's: a restart on a new build
        // keeps the person the first start made.
        .args(
            options
                .script
                .iter()
                .filter(|arg| {
                    first || !matches!(arg.as_str(), "--reset-identity" | "--fresh-desktop")
                })
                .map(String::as_str),
        );
    if !build {
        command.arg("--no-build");
    }
    if options.mode == Mode::Headless && !options.check {
        // The session ends when its runner does, however that ends (`started`).
        command.arg("--until-stdin-closes");
    }
    apps_to_build(&mut command, options);
    let mut session = options.session.clone();
    if options.mode == Mode::Headless {
        // A headless session has no one to answer: the person starts it with a key for their
        // agent.
        session.push("--agent-key".into());
        session.push(options.state.join(AGENT_KEY_FILE).display().to_string());
    }
    if !session.is_empty() {
        command.arg("--").args(&session);
    }
    command
}

/// Build only the apps asked for: the build takes them from `TILO_NESTED_APPS`, as directory names.
pub fn apps_to_build(command: &mut Command, options: &Options) {
    if let Some(apps) = &options.apps
        && std::env::var_os("TILO_NESTED_APPS").is_none()
    {
        let names: Vec<&str> = apps.split_whitespace().collect();
        command.env("TILO_NESTED_APPS", names.join(" "));
    }
}

/// Wait until `ready` exists, or the session ended or took longer than `limit`.
pub fn wait_ready(child: &mut Child, ready: &Path, limit: Duration) -> Result<String, String> {
    let began = Instant::now();
    loop {
        if let Ok(text) = std::fs::read_to_string(ready) {
            return Ok(text);
        }
        if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
            return Err(format!("the session ended before it answered ({status})"));
        }
        if began.elapsed() > limit {
            return Err(format!(
                "the session did not answer within {}",
                seconds(limit)
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn run(repo: &Path, options: &Options) -> Result<ExitCode, String> {
    let began = Instant::now();
    std::fs::create_dir_all(&options.state)
        .map_err(|error| format!("{}: {error}", options.state.display()))?;
    // The session's own record of where it is, which `tilo-control` and `swap` find it by, and the
    // one a caller asked for (`--ready`), written once it answers.
    let ready = options.state.join(READY_FILE);
    let _ = std::fs::remove_file(&ready);
    let _ = std::fs::remove_file(options.state.join(RESTART_FILE));
    if let Some(asked) = &options.ready {
        let _ = std::fs::remove_file(asked);
    }
    let starting = options.state.join(STARTING_FILE);
    let mut build = options.build;
    let mut first = true;
    loop {
        let _ = std::fs::remove_file(&starting);
        let mut child = started(repo, options, &starting, build, first)?;
        // A build and first install take minutes; a session that never answers says why in its log.
        match wait_ready(&mut child, &starting, Duration::from_hours(3)) {
            Ok(text) => {
                // A headless session is driven at once: the apps asked for are open, and have
                // drawn, before it says it is ready.
                if options.mode == Mode::Headless {
                    for app in options
                        .apps
                        .as_deref()
                        .unwrap_or_default()
                        .split_whitespace()
                    {
                        if let Err(why) = open_app(&text, repo, app) {
                            eprintln!("tilo-local: {why}");
                        }
                    }
                }
                write_atomic(&ready, &text)?;
                if let Some(asked) = &options.ready {
                    write_atomic(asked, &text)?;
                }
                eprint!("{}", reach(options, &text, began.elapsed()));
            }
            Err(error) => eprintln!("tilo-local: {error}"),
        }
        // Until the session ends, or `swap` asks for it to start again on a new build.
        let restart = options.state.join(RESTART_FILE);
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|error| error.to_string())? {
                break Some(status);
            }
            if std::fs::remove_file(&restart).is_ok() {
                break None;
            }
            std::thread::sleep(Duration::from_millis(100));
        };
        let Some(status) = status else {
            eprintln!("==> starting the session again on the new build");
            let _ = std::fs::remove_file(&ready);
            check::stop_group(&mut child);
            build = false;
            first = false;
            continue;
        };
        return Ok(status
            .code()
            .and_then(|code| u8::try_from(code).ok())
            .map_or(ExitCode::FAILURE, ExitCode::from));
    }
}

/// Write `text` to `path` via a sibling temp file and atomic rename so concurrent readers
/// never observe a half-written readiness file.
fn write_atomic(path: &Path, text: &str) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let tmp = path.with_extension(format!("tmp.{}", std::process::id()));
    std::fs::write(&tmp, text).map_err(|error| format!("{}: {error}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|error| {
        let _ = std::fs::remove_file(&tmp);
        format!("{}: {error}", path.display())
    })
}

/// What `app`, as `--apps` names it, is opened by: the id the app declares (`files` under
/// `apps/tl` is `so.tilo.file-explorer`, and a package named by its path, `examples/rust-tally`,
/// is `so.tilo.example.rust-tally`), else its own name.
fn opened_as(repo: &Path, app: &str) -> String {
    let dir = if app.contains('/') {
        repo.join(app)
    } else if repo.join("apps/tl").join(app).is_dir() {
        repo.join("apps/tl").join(app)
    } else {
        repo.join("apps").join(app)
    };
    crate::read_tl_app_id(&dir).unwrap_or_else(|| app.to_owned())
}

/// The longest an app asked for at the start has to open and draw: an app that has not drawn by
/// then is said not to have, and the session is ready without it.
pub const APP_OPENS_WITHIN: Duration = Duration::from_mins(1);

/// The workspace starts answering before every package prepared for this
/// session has appeared. Ask the CLI to wait for its offer before opening.
pub fn open_prepared(bin: &Path, id: &str) -> Command {
    let mut command = Command::new(bin.join("tilo"));
    command.args([
        "open",
        "--wait-for-app",
        &APP_OPENS_WITHIN.as_secs().to_string(),
        id,
    ]);
    command
}

/// Open `app` (a directory name under apps/ or apps/tl) in the session `ready` describes, as a
/// person's `tilo open` does, unless a window of it is open already (a session started again on
/// its state keeps its windows), and wait until its window has drawn.
pub fn open_app(ready: &str, repo: &Path, app: &str) -> Result<(), String> {
    // A window announces the id its app declares, which for a tilolang app is not the directory
    // it was built from (`files` is `so.tilo.file-explorer`): the window is the id's, and so is
    // the open — `tilo open` takes an app's id as it takes its name, and takes no directory path.
    let id = opened_as(repo, app);
    let field = |key| json::string_field(ready, key).unwrap_or_default();
    let (control, runtime, bin) = (field("control"), field("runtime"), field("bin"));
    let windows = || -> Result<String, String> {
        let out = Command::new(Path::new(&bin).join("tilo-control"))
            .args(["--socket", &control, "windows", "--json"])
            .output()
            .map_err(|error| format!("tilo-control: {error}"))?;
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let began = Instant::now();
    if drawn_window(&windows()?, &id).is_none() {
        let out = open_prepared(Path::new(&bin), &id)
            .env("TILO_TEST_CONTROL", &control)
            .env("XDG_RUNTIME_DIR", &runtime)
            .output()
            .map_err(|error| format!("{bin}/tilo: {error}"))?;
        if !out.status.success() {
            return Err(format!(
                "`tilo open {id}` failed: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
    }
    while drawn_window(&windows()?, &id) != Some(true) {
        if began.elapsed() > APP_OPENS_WITHIN {
            return Err(format!(
                "{app} did not open within {}: the session is ready without it",
                seconds(APP_OPENS_WITHIN)
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// Whether `windows`, `tilo-control windows --json`, holds a window of the app named `app` (its
/// id `app` or ending `.app`), and whether it has drawn a frame: `None` when it holds none.
fn drawn_window(windows: &str, app: &str) -> Option<bool> {
    let suffix = format!(".{app}");
    windows
        .split("\"app_id\":\"")
        .skip(1)
        .filter_map(|row| {
            let (id, rest) = row.split_once('"')?;
            (id == app || id.ends_with(&suffix)).then_some(rest)
        })
        .map(|rest| {
            rest.split_once("\"frames\":")
                .and_then(|(_, frames)| {
                    let digits: String = frames.chars().take_while(char::is_ascii_digit).collect();
                    digits.parse::<u64>().ok()
                })
                .is_some_and(|frames| frames > 0)
        })
        .reduce(|any, this| any || this)
}

/// nested-session.sh started for `options`. A headless one runs in a process group of its own
/// (a restart stops the group) and ends when this process does: its stdin is a pipe only this
/// process writes, and the script ends the session when that pipe closes
/// (`--until-stdin-closes`), so a runner killed outright leaves no session behind.
fn started(
    repo: &Path,
    options: &Options,
    ready: &Path,
    build: bool,
    first: bool,
) -> Result<Child, String> {
    let mut command = script(repo, options, ready, build, first);
    // A desktop stays in this terminal's process group, which Ctrl-C stops as a whole.
    if options.mode == Mode::Headless {
        command.stdin(std::process::Stdio::piped());
        std::os::unix::process::CommandExt::process_group(&mut command, 0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("could not start nested-session.sh: {error}"))?;
    // Held for this process's life: it closes when the process ends, however it ends.
    std::mem::forget(child.stdin.take());
    Ok(child)
}

/// How to reach the running session, from what it wrote once it answered.
fn reach(options: &Options, ready: &str, took: Duration) -> String {
    let field = |key| json::string_field(ready, key).unwrap_or_default();
    let (control, runtime, bin) = (field("control"), field("runtime"), field("bin"));
    let what = match options.mode {
        Mode::Desktop => "The Tilo desktop is up in its window",
        Mode::Headless => "Tilo is running headless",
    };
    format!(
        "\n==> {what} ({} to start). Ctrl-C stops it.\n\
         \x20   state:      {state}\n\
         \x20   logs:       {state}/logs/session.log\n\
         \x20   drive it:   TILO_TEST_CONTROL={control} {bin}/tilo-control windows\n\
         \x20               (also: list-targets, click TARGET, type TEXT; headless: snapshot FILE.png)\n\
         \x20   MCP server: {runtime}/tilo-session/agent.sock (MCP over newline-delimited JSON-RPC){agent}\n\
         \x20   where:      {runtime}/session.json\n\n",
        seconds(took),
        state = options.state.display(),
        agent = match options.mode {
            Mode::Desktop => String::new(),
            Mode::Headless => format!(
                "\n    an agent:   TILO_AGENT_SOCK={runtime}/tilo-session/agent.sock \\\n\
                 \x20               TILO_AGENT_KEY={key} {bin}/tilo-runtime --connect\n\
                 \x20               (an MCP server on stdio; the key admits it without a click, as an\n\
                 \x20               agent of the session's person, listed and revoked with their devices)",
                key = options.state.join(AGENT_KEY_FILE).display(),
            ),
        },
    )
}

#[cfg(test)]
mod tests {
    use super::{Mode, Options, READY_FILE, RESTART_FILE, drawn_window, opened_as, run};
    use std::time::{Duration, Instant};

    /// `--apps` names an app by the directory it is built from; its window announces the id the
    /// app declares, which for Files is not that directory.
    #[test]
    fn an_app_is_opened_by_the_id_it_declares() {
        let root =
            std::env::temp_dir().join(format!("tilo-local-opened-as-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dir = root.join("apps/tl/files");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("app.tl"),
            "app so.tilo.file-explorer \"Files\" (\n)\n",
        )
        .unwrap();
        assert_eq!(opened_as(&root, "files"), "so.tilo.file-explorer");
        assert_eq!(
            opened_as(&root, "not-installed"),
            "not-installed",
            "an app with no package is opened as it was named"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A stand-in session: it answers, then stays up until the runner's restart kills it; its
    /// second start answers and ends, recording the arguments it was given.
    const RESTARTED: &str = r#"state=; ready=; last=
for arg in "$@"; do
    [[ $last == --state ]] && state=$arg
    [[ $last == --ready ]] && ready=$arg
    last=$arg
done
n=$(ls "$state"/args.* 2>/dev/null | wc -l)
printf '%s\n' "$*" > "$state/args.$((n + 1))"
printf '{"control":"","runtime":"","state":"%s","bin":""}\n' "$state" > "$ready"
[[ $n -ge 1 ]] && exit 0
sleep 30
"#;

    #[test]
    fn a_restart_does_not_take_the_first_start_s_one_shot_flags() {
        let root = std::env::temp_dir().join(format!("tilo-local-restart-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("dist/dev")).unwrap();
        std::fs::write(root.join("dist/dev/nested-session.sh"), RESTARTED).unwrap();
        let state = root.join("state");
        let options = Options {
            mode: Mode::Headless,
            state: state.clone(),
            build: false,
            check: false,
            ready: None,
            apps: None,
            script: vec!["--reset-identity".to_owned()],
            session: Vec::new(),
        };
        let repo = root.clone();
        let runner = std::thread::spawn(move || run(&repo, &options));
        // The restart `swap` asks for, once the first start has answered.
        let ready = state.join(READY_FILE);
        let began = Instant::now();
        while !ready.is_file() {
            assert!(
                began.elapsed() < Duration::from_secs(20),
                "the first start never answered"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        std::fs::write(state.join(RESTART_FILE), "nested-session-bus").unwrap();
        assert_eq!(
            runner.join().unwrap().unwrap(),
            std::process::ExitCode::SUCCESS
        );
        let first = std::fs::read_to_string(state.join("args.1")).unwrap();
        let restart = std::fs::read_to_string(state.join("args.2")).unwrap();
        assert!(first.contains("--reset-identity"));
        assert!(!restart.contains("--reset-identity"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn an_apps_window_is_found_by_its_name_and_drawn_once_it_has_a_frame() {
        let device = r#"{"workspace":"Home","app_id":"tilo.device","title":"Device","frames":0}"#;
        let opening = r#"{"workspace":"Home","app_id":"so.tilo.notes","title":"Notes","frames":0}"#;
        let drawn = r#"{"workspace":"Home","app_id":"so.tilo.notes","title":"Notes","frames":12}"#;
        assert_eq!(drawn_window(&format!("[{device}]"), "notes"), None);
        assert_eq!(
            drawn_window(&format!("[{opening},{device}]"), "notes"),
            Some(false)
        );
        assert_eq!(
            drawn_window(&format!("[{device},{drawn}]"), "notes"),
            Some(true)
        );
        assert_eq!(
            drawn_window(&format!("[{drawn}]"), "otes"),
            None,
            "a name is the whole last part"
        );
        assert_eq!(drawn_window("No windows are open\n", "notes"), None);
    }
}
