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
    let mounts = tilo_paths::home()?.join("Remote");
    let state = tilo_paths::state_dir()?.join("tilo/cloud");
    // The session starts it, so the person's act is already given: its connection at the API
    // socket is handed over before it can make one.
    programs.started_here(&program);
    let stop = Arc::new(AtomicBool::new(false));
    let pid = Arc::new(AtomicI32::new(0));
    let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
    let api = api.to_path_buf();
    let places = Places { mounts, state };
    let thread = std::thread::Builder::new()
        .name("tilo-cloud-service".to_owned())
        .spawn(move || supervise(&program, &api, &places, &thread_stop, &thread_pid))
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

/// Where the service keeps its mounts and the state of each account.
struct Places {
    mounts: PathBuf,
    state: PathBuf,
}

/// Keep `program` serving `api` until `stop` is told: start it, wait for it to end, and start it
/// again after a pause that grows while it ends at once.
fn supervise(program: &Path, api: &Path, places: &Places, stop: &AtomicBool, pid: &AtomicI32) {
    let mut pause = RESTART_LEAST;
    loop {
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let mut command = std::process::Command::new(program);
        command
            .arg(SUBCOMMAND)
            .arg("--mounts-root")
            .arg(&places.mounts)
            .arg("--state-root")
            .arg(&places.state)
            .arg("--fs-binary")
            .arg(program)
            .env(tilo_paths::login::API_SOCKET_ENV, api);
        // The service is the login's: it ends when the session does, however the session ends.
        // Sync is batch work the person never waits on, so it yields to everything they do.
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::process::CommandExt as _;
            // SAFETY: both calls are async-signal-safe, and set one flag and one priority in the
            // child before it runs the program.
            unsafe {
                command.pre_exec(|| {
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                    libc::nice(19);
                    Ok(())
                });
            }
            // Its own group: the mounts it starts are in it, and a login ending signals them all.
            command.process_group(0);
        }
        let started = std::time::Instant::now();
        match command.spawn() {
            Ok(mut child) => {
                pid.store(i32::try_from(child.id()).unwrap_or(0), Ordering::SeqCst);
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
        // A stop asked while the service is restarting is answered before the wait is over.
        let deadline = std::time::Instant::now()
            .checked_add(waking)
            .unwrap_or_else(std::time::Instant::now);
        while std::time::Instant::now() < deadline {
            if stop.load(Ordering::SeqCst) {
                return;
            }
            std::thread::sleep(Duration::from_millis(100).min(waking));
        }
    }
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
        let places = Places {
            mounts: dir.path().join("Remote"),
            state: dir.path().join("state"),
        };
        let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
        let api = dir.path().join("api.sock");
        let thread = std::thread::spawn(move || {
            supervise(&program, &api, &places, &thread_stop, &thread_pid);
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
    #[test]
    fn ending_the_session_stops_the_service() {
        let dir = tempfile::tempdir().unwrap();
        let (program, runs) = program(dir.path(), "fs", "sleep 60");
        let stop = Arc::new(AtomicBool::new(false));
        let pid = Arc::new(AtomicI32::new(0));
        let places = Places {
            mounts: dir.path().join("Remote"),
            state: dir.path().join("state"),
        };
        let (thread_stop, thread_pid) = (Arc::clone(&stop), Arc::clone(&pid));
        let api = dir.path().join("api.sock");
        let thread = std::thread::spawn(move || {
            supervise(&program, &api, &places, &thread_stop, &thread_pid);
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
        let running = Running {
            stop,
            pid,
            thread: Some(thread),
        };
        running.stop();
        assert_eq!(started(&runs), 1, "a stopped service is not started again");
    }
}
