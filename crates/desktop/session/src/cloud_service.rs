//! The person's cloud file accounts service, as this session starts and hands it over.
//!
//! The service (`fs cloud-service`) follows the cloud accounts of the workspaces this device
//! holds and keeps one mount per enabled account under `~/Remote`. It reads those accounts and
//! their sign-ins from the person's own daemon, which answers the person's own code alone: the
//! session starts it, so its connection is the person's own act, and the session takes that
//! connection at the login's API socket and hands it to the daemon as the program it runs
//! ([`crate::app_socket`]).
//!
//! It is the one path that starts the service: a login's graphical session starts it at sign-in,
//! starts it again with growing pauses while it ends by itself, and stops it when the login ends.
//! Nothing else starts a second one, so the mounts have one owner and one control socket.
//!
//! It runs confined ([`fs::cloud::confinement`]), through the launcher's Landlock shim: it
//! reads the system, writes its state and sockets, makes the account folders under `~/Remote`
//! and nothing else, and mounts them through the mounter this session serves for it. A computer
//! with no launcher to confine it with does not run it at all.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use crate::app_socket::Programs;

/// The program that serves the service, named as the image does (`fs cloud-service`).
const PROGRAM: &str = "fs";
/// The subcommand that runs it without a window.
const SUBCOMMAND: &str = "cloud-service";
/// A service that ended by itself waits this long before this session starts it again, doubling
/// each time it ends at once and never past [`RESTART_MOST`].
const RESTART_LEAST: Duration = Duration::from_millis(500);
const RESTART_MOST: Duration = Duration::from_secs(30);
/// How long a run that lasted at least this long resets the pause: it did work before it ended.
const WORKED: Duration = Duration::from_secs(10);
/// How long a login ending waits for the service to stop before it ends it.
const STOP_WITHIN: Duration = Duration::from_secs(20);

/// The service this session runs, kept so its end can stop it.
static RUNNING: OnceLock<Mutex<Option<Running>>> = OnceLock::new();

/// The service as this session started it: the flag that asks it to stop, and its process.
struct Running {
    stop: Arc<AtomicBool>,
    pid: Arc<AtomicI32>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    /// Ask the service to end and wait for it, never past [`STOP_WITHIN`]: a login ending does
    /// not wait on a service that will not stop, and the service is ended for it.
    fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let pid = self.pid.load(Ordering::SeqCst);
        signal(pid, libc::SIGTERM);
        let Some(thread) = self.thread.take() else {
            return;
        };
        let deadline = std::time::Instant::now()
            .checked_add(STOP_WITHIN)
            .unwrap_or_else(std::time::Instant::now);
        while !thread.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !thread.is_finished() {
            signal(pid, libc::SIGKILL);
        }
        let _ = thread.join();
    }
}

/// Signal the group the service leads, so the mounts it started end with it, as the unit's own
/// group did: nothing of the person's is left mounting a folder the login no longer serves.
fn signal(pid: i32, signal: libc::c_int) {
    if pid > 0 {
        // SAFETY: `kill` takes plain integers; a negative pid names the process group the service
        // leads, and a pid this session started is its own.
        unsafe {
            libc::kill(pid.saturating_neg(), signal);
        }
    }
}

/// Start the files service for the person, handing its connection over through the session's API
/// socket at `api`, and keep it running for as long as the session does. `None` where this
/// computer installs no `fs` program.
pub(crate) fn start(api: &Path, programs: &Arc<Programs>) -> Option<()> {
    let program = helper()?;
    let Some(shim) = tilo_app_launch::PlanContext::find_launcher() else {
        tracing::warn!(
            "no tilo-launcher is installed to confine the files service: it is not started"
        );
        return None;
    };
    let mounts = tilo_paths::home()?.join("Remote");
    let state = tilo_paths::state_dir()?.join("tilo/cloud");
    let control = tilo_fs_client::cloud::default_socket()?;
    let files = tilo_fs_client::cloud::default_files_socket()?;
    // The session starts it, so the person's act is already given: its connection at the API
    // socket is handed over before it can make one.
    programs.started_here(&program);
    let stop = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(AtomicI32::new(0));
    let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
    let api = api.to_path_buf();
    let places = Places {
        mounts,
        state,
        control,
        files,
    };
    let thread = std::thread::Builder::new()
        .name("tilo-cloud-service".to_owned())
        .spawn(move || supervise(&program, &shim, &api, &places, &thread_stop, &thread_pid))
        .map_err(|error| tracing::warn!(%error, "the files service cannot be started"))
        .ok()?;
    *RUNNING
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Running {
        stop,
        pid,
        thread: Some(thread),
    });
    Some(())
}

/// Stop the files service this session runs, as a login ending does. Nothing happens when this
/// session runs none.
pub fn stop() {
    let running = RUNNING
        .get_or_init(Mutex::default)
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .take();
    if let Some(running) = running {
        running.stop();
    }
}

/// Where the service keeps its mounts and the state of each account, and the sockets it serves.
struct Places {
    mounts: PathBuf,
    state: PathBuf,
    /// Its account control socket, in a directory of its own that Settings is granted.
    control: PathBuf,
    /// Its file socket, in a directory beside that grant.
    files: PathBuf,
}

impl Places {
    /// What `program` is allowed, confined by the launcher's shim at `shim`.
    fn confinement(&self, program: &Path, shim: &Path) -> fs::cloud::confinement::Confinement {
        fs::cloud::confinement::Confinement {
            shim: shim.to_path_buf(),
            program: program.to_path_buf(),
            mounts_root: self.mounts.clone(),
            state_root: self.state.clone(),
            sockets: [&self.control, &self.files]
                .into_iter()
                .filter_map(|socket| socket.parent().map(Path::to_path_buf))
                .collect(),
        }
    }

    /// The service's command line, after the program.
    fn arguments(&self, program: &Path) -> Vec<std::ffi::OsString> {
        [
            SUBCOMMAND.as_ref(),
            "--mounts-root".as_ref(),
            self.mounts.as_os_str(),
            "--state-root".as_ref(),
            self.state.as_os_str(),
            "--fs-binary".as_ref(),
            program.as_os_str(),
            "--control-socket".as_ref(),
            self.control.as_os_str(),
            "--file-socket".as_ref(),
            self.files.as_os_str(),
        ]
        .into_iter()
        .map(std::ffi::OsStr::to_os_string)
        .collect()
    }
}

/// Keep `program` serving `api` until `stop` is told, confined by `shim`: start it, wait for it
/// to end, and start it again after a pause that grows while it ends at once.
fn supervise(
    program: &Path,
    shim: &Path,
    api: &Path,
    places: &Places,
    stop: &AtomicBool,
    pid: &AtomicI32,
) {
    let mut pause = RESTART_LEAST;
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let mut confined = match places
            .confinement(program, shim)
            .command(places.arguments(program))
        {
            Ok(confined) => confined,
            Err(error) => {
                // Never started without its confinement: it waits and is tried again.
                tracing::warn!(%error, "the files service's confinement cannot be made");
                if wait(pause, stop) {
                    return;
                }
                pause = pause.saturating_mul(2).min(RESTART_MOST);
                continue;
            }
        };
        let command = &mut confined.command;
        command.env(tilo_paths::login::API_SOCKET_ENV, api);
        // The service is the login's: it ends when the session does, however the session ends.
        // Sync is batch work the person never waits on, so it yields to everything they do.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt as _;
            // SAFETY: plain syscalls, async-signal-safe: one flag and the priorities, set in the
            // child before it runs the program.
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    // A priority the kernel will not lower is no reason to keep the files away.
                    let _ = launcher::performance::apply_background_hints();
                    Ok(())
                });
            }
            // Its own group: the mounts it starts are in it, and a login ending signals them all.
            command.process_group(0);
        }
        let started = std::time::Instant::now();
        match confined.spawn() {
            Ok((mut child, mounter)) => {
                pid.store(i32::try_from(child.id()).unwrap_or(0), Ordering::SeqCst);
                // Its mounts are asked of this session for as long as it or one of them runs.
                if let Err(error) = std::thread::Builder::new()
                    .name("tilo-cloud-mounts".to_owned())
                    .spawn(move || mounter.serve())
                {
                    tracing::warn!(%error, "the files service's mounts cannot be answered");
                }
                let _ = child.wait();
                pid.store(0, Ordering::SeqCst);
                if stop.load(Ordering::SeqCst) {
                    return;
                }
                if started.elapsed() >= WORKED {
                    pause = RESTART_LEAST;
                }
            }
            Err(error) => {
                tracing::warn!(%error, "the files service did not start");
            }
        }
        let waking = pause.min(RESTART_MOST);
        pause = pause.saturating_mul(2).min(RESTART_MOST);
        if wait(waking, stop) {
            return;
        }
    }
}

/// Wait `waking`, or less when `stop` is told meanwhile: whether it was. A stop asked while the
/// service is restarting is answered before the wait is over.
fn wait(waking: Duration, stop: &AtomicBool) -> bool {
    let deadline = std::time::Instant::now()
        .checked_add(waking)
        .unwrap_or_else(std::time::Instant::now);
    while std::time::Instant::now() < deadline {
        if stop.load(Ordering::SeqCst) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100).min(waking));
    }
    stop.load(Ordering::SeqCst)
}

/// The `fs` program this login installs: beside this session's own image, else where the image
/// puts it.
fn helper() -> Option<PathBuf> {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(PROGRAM)));
    beside
        .into_iter()
        .chain([PathBuf::from("/usr/bin").join(PROGRAM)])
        .find(|path| is_executable(path))
        // The kernel names the process by the file it runs, so the path a connection is
        // recognized by is the one its links lead to.
        .and_then(|path| std::fs::canonicalize(path).ok())
}

/// Whether `path` is a program this login can run.
fn is_executable(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt as _;

    /// A program at `dir`/name that appends a line to `runs` each time it starts, then does what
    /// `body` says.
    fn program(dir: &Path, name: &str, body: &str) -> (PathBuf, PathBuf) {
        let runs = dir.join("runs");
        let path = dir.join(name);
        std::fs::write(
            &path,
            format!("#!/bin/sh\necho run >> '{}'\n{body}\n", runs.display()),
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        (path, runs)
    }

    /// Where a test's service keeps its folders and sockets, all under `dir`.
    fn places(dir: &Path) -> Places {
        Places {
            mounts: dir.join("Remote"),
            state: dir.join("state"),
            control: dir.join("run/tilo-fs-cloud/control.sock"),
            files: dir.join("run/tilo-fs-cloud-files/files.sock"),
        }
    }

    /// A stand-in for the launcher's shim that runs the command after `--` as it is: for the
    /// tests of when the service runs, not of what it may do.
    fn passing_shim(dir: &Path) -> PathBuf {
        let path = dir.join("shim");
        std::fs::write(
            &path,
            "#!/bin/sh\nwhile [ \"$1\" != -- ]; do shift; done\nshift\nexec \"$@\"\n",
        )
        .unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn started(runs: &Path) -> usize {
        std::fs::read_to_string(runs)
            .map(|text| text.lines().count())
            .unwrap_or_default()
    }

    /// A service that ends by itself is started again, with growing pauses, for as long as the
    /// session runs.
    #[test]
    fn the_files_service_is_started_again_after_it_ends() {
        let dir = tempfile::tempdir().unwrap();
        let (program, runs) = program(dir.path(), "fs", "exit 1");
        let stop = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicI32::new(0));
        let places = places(dir.path());
        let shim = passing_shim(dir.path());
        let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
        let api = dir.path().join("api.sock");
        let thread = std::thread::spawn(move || {
            supervise(&program, &shim, &api, &places, &thread_stop, &thread_pid);
        });
        // Two starts: the first run, and one after it ended.
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(20))
            .unwrap_or_else(std::time::Instant::now);
        while started(&runs) < 2 {
            assert!(
                std::time::Instant::now() < deadline,
                "the service was not started again"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        stop.store(true, Ordering::SeqCst);
        thread.join().unwrap();
    }

    /// A login ending stops the service it started, and does not wait for it to end by itself.
    /// While it runs, it runs as the batch work it is: at the lowest CPU priority and at the
    /// back of the disk's queue, so it yields to everything the person does.
    #[test]
    fn ending_the_session_stops_the_service() {
        let dir = tempfile::tempdir().unwrap();
        let (program, runs) = program(dir.path(), "fs", "sleep 60");
        let stop = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicI32::new(0));
        let places = places(dir.path());
        let shim = passing_shim(dir.path());
        let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
        let api = dir.path().join("api.sock");
        let thread = std::thread::spawn(move || {
            supervise(&program, &shim, &api, &places, &thread_stop, &thread_pid);
        });
        let deadline = std::time::Instant::now()
            .checked_add(std::time::Duration::from_secs(20))
            .unwrap_or_else(std::time::Instant::now);
        while started(&runs) < 1 || pid.load(Ordering::SeqCst) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the service was not started"
            );
            std::thread::sleep(Duration::from_millis(20));
        }
        let service = pid.load(Ordering::SeqCst);
        let stat = std::fs::read_to_string(format!("/proc/{service}/stat")).unwrap();
        // The fields after the program's name, from its state on: the nice value is the 19th.
        let after_name = stat.rsplit_once(") ").unwrap().1;
        let nice: i32 = after_name.split(' ').nth(16).unwrap().parse().unwrap();
        assert_eq!(nice, 19, "the service runs at the lowest CPU priority");
        // SAFETY: plain integer arguments; the kernel reads a process's I/O priority.
        let io = unsafe { libc::syscall(libc::SYS_ioprio_get, 1, service) };
        assert_eq!(
            io,
            (2 << 13) | 7,
            "the service is last among best-effort disk work"
        );
        let running = Running {
            stop,
            pid,
            thread: Some(thread),
        };
        running.stop();
        assert_eq!(started(&runs), 1, "a stopped service is not started again");
    }

    /// The service the session starts runs in the launcher's confinement: it writes its state
    /// and makes account folders under `~/Remote`, and reads nothing of the person's elsewhere,
    /// nor writes there: a folder of theirs elsewhere is neither read, listed nor written, and a
    /// file (not a folder) under `~/Remote` and the folder its own program is in are not written.
    #[test]
    fn the_started_files_service_writes_its_state_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let places = places(dir.path());
        let elsewhere = dir.path().join("Documents");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let bin = dir.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let report = places.state.join("report");
        let attempt = |what: &str, how: &str| {
            format!(
                "if {how} 2>/dev/null; then echo '{what}: done'; else echo '{what}: refused'; fi"
            )
        };
        std::fs::write(elsewhere.join("letter"), "private").unwrap();
        let body = [
            attempt(
                "reading elsewhere",
                &format!("cat '{}' > /dev/null", elsewhere.join("letter").display()),
            ),
            attempt(
                "listing elsewhere",
                &format!("ls '{}' > /dev/null", elsewhere.display()),
            ),
            attempt(
                "elsewhere",
                &format!("echo planted > '{}'", elsewhere.join("planted").display()),
            ),
            attempt(
                "beside its program",
                &format!("echo planted > '{}'", bin.join("planted").display()),
            ),
            attempt(
                "a file under Remote",
                &format!(
                    "echo planted > '{}'",
                    places.mounts.join("planted").display()
                ),
            ),
            attempt(
                "a folder under Remote",
                &format!("mkdir '{}'", places.mounts.join("Cloud").display()),
            ),
            attempt(
                "its state",
                &format!("echo kept > '{}'", places.state.join("kept").display()),
            ),
        ]
        .join("\n");
        let program = bin.join("fs");
        std::fs::write(
            &program,
            format!(
                "#!/bin/sh\n{{\n{body}\n}} > '{partial}'\nmv '{partial}' '{report}'\nexec sleep 60\n",
                partial = places.state.join("report.part").display(),
                report = report.display(),
            ),
        )
        .unwrap();
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755)).unwrap();
        let shim = tilo_test_env::sibling_binary("launcher", "tilo-launcher");

        let stop = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicI32::new(0));
        let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
        let api = dir.path().join("api.sock");
        let thread = std::thread::spawn(move || {
            supervise(&program, &shim, &api, &places, &thread_stop, &thread_pid);
        });
        let said = tilo_test_env::wait_for("the confined service's report", || {
            std::fs::read_to_string(&report).ok()
        });
        Running {
            stop,
            pid,
            thread: Some(thread),
        }
        .stop();
        assert_eq!(
            said.lines().collect::<Vec<_>>(),
            [
                "reading elsewhere: refused",
                "listing elsewhere: refused",
                "elsewhere: refused",
                "beside its program: refused",
                "a file under Remote: refused",
                "a folder under Remote: done",
                "its state: done",
            ],
        );
        assert!(!elsewhere.join("planted").exists());
        assert!(dir.path().join("Remote/Cloud").is_dir());
    }
}
