//! The held connections the device runs for tilolang apps: the process of an app's own that holds
//! what the app keeps open past one action. That is an outside service whose resources the app's
//! types hold (`docs/architecture/apps.md` §1 and §8; `docs/designs/app-language/README.md`,
//! "origins"), or work with no end the app keeps open, such as a language server
//! (`connections: ["lsp"]`, `tilolang_tilo::held`). It is the app's own process, never one several
//! apps share, so a vault item released to it reaches that app alone. An app whose manifest says
//! it keeps its connection on one device of its workspace (`[entrypoint] connection`) has it
//! started by that device's turn ([`super::connection`]); otherwise the first instance that needs
//! it starts it on the device it runs on.
//!
//! A held connection's process is the app's own launch with no window (`tilo-launcher run
//! --tilolang-connector <origin>`, [`super::linux::connector`]): the launcher gives it exactly the
//! sandbox its signed manifest declares for that origin — the network and the ownership the
//! tilolang process that runs its instances never has — and the app's runtime runs its origin's
//! connector there.
//!
//! One connector runs per app, origin and workspace. It starts the first time an instance needs
//! it, whether or not anyone is signed in at a desktop, and stays up when that instance goes, so
//! what the service says while nothing shows the app waits in it. Each reader (an instance, or a
//! service of the person's desktop session) attaches over a connection of its own: one end is
//! the reader's, the other is handed to the connector over the socket it took with its launch
//! ([`runtime_portal::origin_connector`]).
//!
//! A start answers only once the connector is up: it says so on its socket once it holds the
//! dispatch connection, and a launcher that ends before that is answered with the first of what
//! it wrote, never counted as started.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
#[cfg(target_os = "linux")]
use std::time::Duration;

use runtime_portal::origin_connector;
use runtime_portal::process_link::Descriptor;
use tilo_lock::MutexRecover as _;
use tilo_workspace_service::work::StartRefusal;

/// How long a connector has to say it is up, or end, before its start counts as having come up.
/// A connector that says nothing runs on, on a build older than the word, and a start is not
/// held longer for it.
#[cfg(target_os = "linux")]
const UP_BY: Duration = Duration::from_secs(2);

/// How long a connector that ended has to have written its last error line.
#[cfg(target_os = "linux")]
const SAID_BY: Duration = Duration::from_secs(2);

/// How many of its first error lines a connector that did not come up is reported by.
#[cfg(target_os = "linux")]
const SAID_LINES: usize = 8;

/// Which held connection: the app, its kind (an origin, or a kind of held connection) and the
/// workspace.
type Key = (String, String, String);

/// A held connection's process, as the platform's launcher started it: on Linux, as every
/// launch of an app is started, by the device's app host where the daemon is the device's.
#[cfg(target_os = "linux")]
pub(crate) type Process = super::AppProcess;
/// A held connection's process, as the platform's launcher started it.
#[cfg(any(target_os = "android", windows))]
pub(crate) type Process = std::process::Child;
/// A held connection's process, as the platform's launcher started it.
#[cfg(target_os = "macos")]
pub(crate) type Process = launcher_macos::LaunchedApp;

/// What a connector wrote last, which says why one that ran ended, and whether the reader is
/// still reading: a connector that ended may still be writing its last words.
#[derive(Default)]
struct Tail {
    last: VecDeque<String>,
    /// Whether the reader of a connector's error output still reads: only the Linux launcher's
    /// start hands it a pipe.
    #[cfg(target_os = "linux")]
    reading: bool,
}

/// A running held connection: the device's end of its process's socket, the process, what it has
/// written, and when it started.
struct Running {
    socket: Descriptor,
    child: Process,
    tail: Arc<Mutex<Tail>>,
    started: std::time::Instant,
}

/// A connector that ended on its own: why, and how long it ran before it did.
struct Death {
    reason: String,
    up: std::time::Duration,
}

impl Running {
    /// What this connector says of its end, waiting a moment for the last of its error output to
    /// be read, as `key`'s app and origin name it.
    fn death(&self, (app, origin, _): &Key) -> Death {
        #[cfg(target_os = "linux")]
        {
            let by = std::time::Instant::now()
                .checked_add(SAID_BY)
                .unwrap_or_else(std::time::Instant::now);
            loop {
                if !self.tail.lock_recover().reading || std::time::Instant::now() >= by {
                    break;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        let said = {
            let tail = self.tail.lock_recover();
            tail.last.iter().cloned().collect::<Vec<_>>().join(" | ")
        };
        let reason = if said.is_empty() {
            format!("{app}'s {origin} connector ended soon after it came up")
        } else {
            format!("{app}'s {origin} connector ended soon after it came up: {said}")
        };
        Death {
            reason,
            up: self.started.elapsed(),
        }
    }
}

/// Why a connector was not attached: no start was tried because this device is waiting a failure
/// of it out, one was refused before it ran, or it ran and did not come up.
#[derive(Debug)]
pub(crate) enum Unstarted {
    /// This device keeps a failure of the connector already, and is waiting it out: nothing was
    /// started, so this is no new failure and no new wait.
    Resting(StartRefusal),
    /// The start did not run: the fault, in its own words.
    Refused(String),
    /// It was started and ended before it came up: how it ended, and what it said.
    Ended(Ended),
}

/// How a connector that was started ended, when the launcher said: its exit code, or the signal
/// that ended it, and the first of its error lines.
#[derive(Debug)]
pub(crate) struct Ended {
    pub code: Option<i32>,
    pub signal: Option<i32>,
    pub said: String,
}

impl Unstarted {
    /// Why it is not attached, in the words the person reads.
    #[cfg(test)]
    pub(crate) fn reason(self) -> String {
        match self {
            Self::Resting(refusal) => refusal.reason,
            Self::Refused(why) => why,
            Self::Ended(ended) => ended.said,
        }
    }
}

/// What hands a started connector its connection to the device's dispatch, before any reader:
/// the connector's socket, its app, its workspace and its pid.
pub type Actions = dyn Fn(&Descriptor, &str, &str, u32) -> std::io::Result<()> + Send + Sync;

/// The pid a started connector runs as, as the launch record names it: the system's own.
#[cfg(any(target_os = "linux", target_os = "android", windows))]
pub(crate) fn pid(process: &Process) -> u32 {
    process.id()
}

/// [`pid`] where the launcher reports its pid as an `i32`, which names one only where it fits.
#[cfg(target_os = "macos")]
pub(crate) fn pid(process: &Process) -> Option<u32> {
    u32::try_from(process.pid()).ok()
}

/// The held connections this device runs, by app, kind and workspace.
#[derive(Default)]
pub(crate) struct Connectors {
    running: Mutex<HashMap<Key, Running>>,
    /// The connectors that ended on their own, by workspace and app, until the turn that keeps
    /// them reads why and backs off.
    deaths: Mutex<HashMap<(String, String), Death>>,
    actions: std::sync::OnceLock<Box<Actions>>,
}

impl Connectors {
    /// Hand each connector this device starts the connection to its dispatch through `actions`
    /// from now on.
    pub(crate) fn hand_actions(&self, actions: Box<Actions>) {
        let _ = self.actions.set(actions);
    }

    /// Attach `theirs`, the connector's end of a reader's connection, to the connector of `app`'s
    /// `origin` in `workspace`, starting the connector when none runs for this app, origin and
    /// workspace. `start` starts the connector's process, handed the socket given; a failure it
    /// answers is the caller's to count, whether it was refused or ended.
    ///
    /// # Errors
    /// The connector cannot be started, or takes no connection.
    pub(crate) fn attach(
        &self,
        (app, origin, workspace): (&str, &str, &str),
        theirs: &Descriptor,
        start: &dyn Fn(&Descriptor) -> Result<Process, Unstarted>,
    ) -> Result<(), Unstarted> {
        let key = (app.to_owned(), origin.to_owned(), workspace.to_owned());
        // The lock is held across a start, so two readers never start two processes.
        let mut running = self.running.lock_recover();
        if let Some(connector) = running.get(&key) {
            match origin_connector::send_attachment(&connector.socket, theirs) {
                Ok(()) => return Ok(()),
                Err(error) => {
                    tracing::info!(%error, app, origin, "an origin connector's socket is closed");
                    if let Some(mut closed) = running.remove(&key) {
                        self.note_death(&key, &closed);
                        let _ = closed.child.kill();
                        reap(closed.child);
                    }
                }
            }
        }
        let (ours, socket) = origin_connector::pair().map_err(|error| {
            Unstarted::Refused(format!("no socket for {app}'s {origin} connector: {error}"))
        })?;
        let mut child = start(&socket)?;
        drop(socket);
        // What it writes as it starts is kept for why it did not come up, and the last of it for
        // why one that ran ended; all of it is the log's.
        let tail = Arc::new(Mutex::new(Tail::default()));
        #[cfg(target_os = "linux")]
        let said = child.stderr.take().map(|stderr| {
            let (sender, receiver) = std::sync::mpsc::channel();
            let tag = format!("{app} {origin}");
            let kept = Arc::clone(&tail);
            kept.lock_recover().reading = true;
            match std::thread::Builder::new()
                .name("connector-err".into())
                .spawn(move || {
                    let _ = sender.send(first_lines(stderr, &tag, &kept));
                }) {
                Ok(_) => receiver,
                Err(error) => {
                    tracing::debug!(%error, app, origin, "a connector's error output is not read");
                    tail.lock_recover().reading = false;
                    receiver
                }
            }
        });
        #[cfg(not(target_os = "linux"))]
        let said: Option<std::sync::mpsc::Receiver<Vec<String>>> = None;
        #[cfg(target_os = "macos")]
        let child_pid = pid(&child).unwrap_or(0);
        #[cfg(not(target_os = "macos"))]
        let child_pid = pid(&child);
        // The connection to this device's dispatch comes before any reader's: what an app that
        // signs in calls the published actions over.
        let Some(actions) = self.actions.get() else {
            let _ = child.kill();
            reap(child);
            return Err(Unstarted::Refused(format!(
                "{app} cannot reach {origin} yet: this device hands no app a connection to its \
                 actions"
            )));
        };
        let attached = actions(&ours, app, workspace, child_pid)
            .map_err(|error| {
                format!("{app}'s {origin} connector took no connection to this device: {error}")
            })
            .and_then(|()| {
                origin_connector::send_attachment(&ours, theirs).map_err(|error| {
                    format!("{app}'s {origin} connector took no connection: {error}")
                })
            });
        if let Err(error) = attached {
            // A start that took no connection is a start that did not come up, whichever moment
            // the process's end was noticed at: what it said of its own end is the failure, as it
            // is for one that ends while this device waits for it to come up. Reading it that way
            // keeps one exit one failure, and one app's row says one thing.
            tracing::debug!(%error, app, origin, "an origin connector took no connection");
            return Err(Unstarted::Ended(ended_before_up(
                app, origin, &mut child, said,
            )));
        }
        // A launcher that fails to start the app ends here, before it ever reads a reader: the
        // start did not come up, and what it said is why. One that runs on past the wait is up.
        // Only the Linux launcher holds a start back, so only its start is waited on.
        #[cfg(target_os = "linux")]
        let went_up = came_up(&mut child, &ours);
        #[cfg(not(target_os = "linux"))]
        let went_up: Result<(), ()> = Ok(());
        if went_up.is_err() {
            return Err(Unstarted::Ended(ended_before_up(
                app, origin, &mut child, said,
            )));
        }
        tracing::info!(app, origin, workspace, "an origin connector started");
        running.insert(
            key,
            Running {
                socket: ours,
                child,
                tail,
                started: std::time::Instant::now(),
            },
        );
        drop(running);
        Ok(())
    }

    /// Keep what `connector` says of its end against `key`, for the turn that keeps it to read.
    fn note_death(&self, key: &Key, connector: &Running) {
        let death = connector.death(key);
        self.deaths
            .lock_recover()
            .insert((key.2.clone(), key.0.clone()), death);
    }
}

impl Connectors {
    /// Whether a connector of `app` runs in `workspace` now, keeping what a connector of it that
    /// ended on its own says of why.
    pub(crate) fn runs(&self, app: &str, workspace: &str) -> bool {
        let dead: Vec<(Key, Running)> = {
            let mut running = self.running.lock_recover();
            let keys: Vec<Key> = running
                .keys()
                .filter(|(of, _, inside)| of == app && inside == workspace)
                .cloned()
                .collect();
            let mut dead = Vec::new();
            for key in keys {
                let Some(mut connector) = running.remove(&key) else {
                    continue;
                };
                if alive(&mut connector.child) {
                    running.insert(key, connector);
                } else {
                    dead.push((key, connector));
                }
            }
            drop(running);
            dead
        };
        // What it said of its end may still be being read: wait for it outside the connectors'
        // lock, so no start waits on a dead one's last words.
        for (key, connector) in dead {
            self.note_death(&key, &connector);
        }
        self.running
            .lock_recover()
            .keys()
            .any(|(of, _, inside)| of == app && inside == workspace)
    }

    /// Whether a connector of `app` in `workspace` ended on its own since the last start or read.
    pub(crate) fn has_ended(&self, app: &str, workspace: &str) -> bool {
        self.deaths
            .lock_recover()
            .contains_key(&(workspace.to_owned(), app.to_owned()))
    }

    /// What a connector of `app` in `workspace` that ended on its own said of why, and how long
    /// it ran: `None` when it did not end on its own since the last start.
    pub(crate) fn ended(
        &self,
        app: &str,
        workspace: &str,
    ) -> Option<(String, std::time::Duration)> {
        self.deaths
            .lock_recover()
            .remove(&(workspace.to_owned(), app.to_owned()))
            .map(|death| (death.reason, death.up))
    }

    /// Stop every connector of `app` in `workspace`.
    pub(crate) fn stop(&self, app: &str, workspace: &str) {
        // A person's stop is no failure to report.
        self.deaths
            .lock_recover()
            .remove(&(workspace.to_owned(), app.to_owned()));
        let stopped: Vec<Running> = {
            let mut running = self.running.lock_recover();
            let keys: Vec<Key> = running
                .keys()
                .filter(|(of, _, inside)| of == app && inside == workspace)
                .cloned()
                .collect();
            let stopped = keys.iter().filter_map(|key| running.remove(key)).collect();
            drop(running);
            stopped
        };
        for mut connector in stopped {
            tracing::info!(app, workspace, "an origin connector stopped");
            let _ = connector.child.kill();
            reap(connector.child);
        }
    }
}

impl Drop for Connectors {
    fn drop(&mut self) {
        let started = std::mem::take(&mut *self.running.lock_recover());
        for (_, mut running) in started {
            let _ = running.child.kill();
            reap(running.child);
        }
    }
}

/// Whether the connector behind `socket` came up: it said so ([`origin_connector::say_ready`]),
/// or it ran on past [`UP_BY`] without ending, as a build older than the word does. `Err` when it
/// ended first, which a start must not count as started.
#[cfg(target_os = "linux")]
fn came_up(child: &mut Process, socket: &Descriptor) -> Result<(), ()> {
    came_up_reading(child, socket, |watcher| {
        origin_connector::heard_ready(watcher)
    })
}

/// [`came_up`], with the word read off the socket by `read`, on a thread of its own.
#[cfg(target_os = "linux")]
fn came_up_reading(
    child: &mut Process,
    socket: &Descriptor,
    read: impl FnOnce(&Descriptor) -> std::io::Result<Option<u8>> + Send + 'static,
) -> Result<(), ()> {
    use std::sync::mpsc::RecvTimeoutError;
    // The word comes on the socket the connector was started with, read on a thread of its own
    // so the wait can look at the process too.
    let Ok(watcher) = socket.try_clone() else {
        return Ok(());
    };
    let (sender, receiver) = std::sync::mpsc::channel();
    if std::thread::Builder::new()
        .name("connector-up".into())
        .spawn(move || {
            let _ = sender.send(read(&watcher));
        })
        .is_err()
    {
        return Ok(());
    }
    let by = std::time::Instant::now()
        .checked_add(UP_BY)
        .unwrap_or_else(std::time::Instant::now);
    // Whether it let go of its socket, which it does as it ends: the wait then goes on for its
    // end, whose status and last words are the answer, rather than killing it short of them.
    let mut let_go = false;
    loop {
        match receiver.recv_timeout(Duration::from_millis(10)) {
            Ok(Ok(Some(_))) => return Ok(()),
            // It let go of its socket, or said something that is no word of being up: it ended.
            Ok(Ok(None) | Err(_)) | Err(RecvTimeoutError::Disconnected) => return Err(()),
            Err(RecvTimeoutError::Timeout) => {}
        }
        let ended = !alive(child);
        let hung_up = runtime_portal::process_link::hung_up(socket);
        if ended && hung_up {
            // It ended and let go of its socket, and may have said it was up just before: what
            // it said stays queued on the socket, and with no one left to write, the reader
            // takes it, or the socket's end, without waiting on anyone, however late it runs.
            return match receiver.recv() {
                Ok(Ok(Some(_))) => Ok(()),
                _ => Err(()),
            };
        }
        let_go |= hung_up;
        if std::time::Instant::now() >= by {
            return if let_go || ended { Err(()) } else { Ok(()) };
        }
    }
}

/// Why a connector that did not come up is reported by: how it ended, and the first of its error
/// lines.
#[cfg(target_os = "linux")]
fn connector_ended(
    app: &str,
    origin: &str,
    status: Option<std::process::ExitStatus>,
    lines: &[String],
) -> String {
    let status = status.map_or_else(
        || "it did not say how it ended".to_owned(),
        |s| s.to_string(),
    );
    let said = lines.join(" | ");
    if said.is_empty() {
        format!("{app}'s {origin} connector ended as it started ({status})")
    } else {
        format!("{app}'s {origin} connector ended as it started ({status}): {said}")
    }
}

/// Why a connector that ended before it came up is reported: how it ended, and the first of its
/// error lines. Its child is reaped here.
#[cfg(target_os = "linux")]
fn ended_before_up(
    app: &str,
    origin: &str,
    child: &mut Process,
    said: Option<std::sync::mpsc::Receiver<Vec<String>>>,
) -> Ended {
    use std::os::unix::process::ExitStatusExt as _;
    // It may still be ending, its last words not written yet: wait a moment for its own end,
    // whose status and words are the answer, before killing it short.
    let by = std::time::Instant::now()
        .checked_add(SAID_BY)
        .unwrap_or_else(std::time::Instant::now);
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if std::time::Instant::now() < by => {
                std::thread::sleep(Duration::from_millis(5));
            }
            _ => {
                let _ = child.kill();
                break child.wait().ok();
            }
        }
    };
    let lines = said
        .and_then(|receiver| receiver.recv_timeout(SAID_BY).ok())
        .unwrap_or_default();
    let said = connector_ended(app, origin, status, &lines);
    let (code, signal) = status.map_or((None, None), |status| (status.code(), status.signal()));
    Ended { code, signal, said }
}

/// [`ended_before_up`] where a connector's own launch is not the Linux launcher's.
#[cfg(not(target_os = "linux"))]
fn ended_before_up(
    app: &str,
    origin: &str,
    _child: &mut Process,
    _said: Option<std::sync::mpsc::Receiver<Vec<String>>>,
) -> Ended {
    Ended {
        code: None,
        signal: None,
        said: format!("{app}'s {origin} connector ended as it started"),
    }
}

/// The first of what `stderr` says, up to [`SAID_LINES`] lines, logged as it comes and read to the
/// end so the process is never held up by an unread pipe. The same lines, and the last ones, are
/// kept in `tail` for a start that did not come up and for one that ended soon after it did.
#[cfg(target_os = "linux")]
fn first_lines(mut stderr: impl std::io::Read, tag: &str, tail: &Mutex<Tail>) -> Vec<String> {
    let mut kept: Vec<String> = Vec::new();
    let mut chunk = [0_u8; 4096];
    let mut lines = wire_frame::BoundedLines::new(wire_frame::LINE_BYTES);
    let mut keep = |bytes: &[u8], truncated: bool| {
        let mut line = String::from_utf8_lossy(bytes).into_owned();
        if truncated {
            line.push_str("… [truncated]");
        }
        tracing::info!(
            target: tilo_startup_metrics::APP_OUTPUT_TARGET,
            "[connector {tag}] {line}"
        );
        if kept.len() < SAID_LINES {
            kept.push(line.clone());
        }
        let mut tail = tail.lock_recover();
        if tail.last.len() == SAID_LINES {
            tail.last.pop_front();
        }
        tail.last.push_back(line);
    };
    loop {
        let read = match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        lines.push(chunk.get(..read).unwrap_or_default(), &mut keep);
    }
    lines.finish(keep);
    tail.lock_recover().reading = false;
    kept
}

/// Whether `process` still runs.
fn alive(process: &mut Process) -> bool {
    #[cfg(any(target_os = "linux", target_os = "android", windows))]
    {
        matches!(process.try_wait(), Ok(None))
    }
    #[cfg(target_os = "macos")]
    {
        // SAFETY: signal 0 only asks whether the process exists; it sends nothing.
        unsafe { libc::kill(process.pid(), 0) == 0 }
    }
}

/// Reap `child` on a thread of its own; where none can start, here.
fn reap(child: Process) {
    let slot = std::sync::Arc::new(Mutex::new(Some(child)));
    let theirs = std::sync::Arc::clone(&slot);
    let spawned = std::thread::Builder::new()
        .name("tilo-reaper".to_owned())
        .spawn(move || {
            let taken = theirs.lock_recover().take();
            if let Some(mut child) = taken {
                let _ = child.wait();
            }
        });
    if spawned.is_err()
        && let Some(mut child) = slot.lock_recover().take()
    {
        let _ = child.wait();
    }
}

// The tests start each connector as a plain child process, as the Linux launcher's is.
#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::fd::OwnedFd;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use tilo_test_env::SpawnUnderEnvLock as _;

    /// A connector process that keeps its socket and reads what it is sent until it closes.
    fn connector_process(socket: &OwnedFd) -> Result<Process, Unstarted> {
        use std::os::fd::AsFd as _;
        let socket = socket
            .as_fd()
            .try_clone_to_owned()
            .map_err(|error| Unstarted::Refused(error.to_string()))?;
        std::process::Command::new("/bin/sh")
            .args(["-c", "exec cat >/dev/null"])
            .stdin(std::process::Stdio::from(socket))
            .spawn_locked()
            .map(Process::here)
            .map_err(|error| Unstarted::Refused(error.to_string()))
    }

    /// One connector runs per app, origin and workspace: the second instance attaches to the
    /// one the first started, and another workspace starts its own.
    #[test]
    fn one_connector_runs_per_app_origin_and_workspace() {
        let connectors = Connectors::default();
        connectors.hand_actions(Box::new(|_, _, _, _| Ok(())));
        let started = AtomicUsize::new(0);
        let start = |socket: &OwnedFd| {
            started.fetch_add(1, Ordering::SeqCst);
            connector_process(socket)
        };
        for workspace in ["one", "one", "two"] {
            let (_reader, theirs) = origin_connector::connection().unwrap();
            connectors
                .attach(("so.tilo.mail", "imap", workspace), &theirs, &start)
                .unwrap();
        }
        assert_eq!(started.load(Ordering::SeqCst), 2);
    }

    /// A connector that said it was up and ended before this device's reader got to its word
    /// came up all the same: the word stays on its socket, and the start reads it however late
    /// the reader runs. One that ended saying nothing did not come up.
    #[test]
    fn a_connectors_word_counts_however_late_it_is_read_after_it_ended() {
        let late = |watcher: &Descriptor| {
            std::thread::sleep(Duration::from_millis(300));
            origin_connector::heard_ready(watcher)
        };
        for said_up in [true, false] {
            let (ours, theirs) = origin_connector::pair().unwrap();
            if said_up {
                origin_connector::say_ready(&theirs).unwrap();
            }
            drop(theirs);
            let mut child = std::process::Command::new("/bin/true")
                .spawn_locked()
                .map(Process::here)
                .unwrap();
            child.wait().unwrap();
            assert_eq!(
                came_up_reading(&mut child, &ours, late),
                if said_up { Ok(()) } else { Err(()) },
                "said it was up: {said_up}"
            );
        }
    }

    /// A connector does not start where this device hands no app its actions, and a launch that
    /// fails starts nothing.
    #[test]
    fn a_connector_that_cannot_start_runs_nowhere() {
        let connectors = Connectors::default();
        let (_reader, theirs) = origin_connector::connection().unwrap();
        let refused = connectors
            .attach(("so.tilo.mail", "imap", "one"), &theirs, &connector_process)
            .unwrap_err()
            .reason();
        assert!(
            refused.contains("hands no app a connection to its actions"),
            "{refused}"
        );
        connectors.hand_actions(Box::new(|_, _, _, _| Ok(())));
        let refused = connectors
            .attach(("so.tilo.mail", "imap", "one"), &theirs, &|_| {
                Err(Unstarted::Refused(
                    "so.tilo.mail is not installed here".to_owned(),
                ))
            })
            .unwrap_err()
            .reason();
        assert!(refused.contains("not installed"), "{refused}");
        assert!(connectors.running.lock_recover().is_empty());
    }
}
