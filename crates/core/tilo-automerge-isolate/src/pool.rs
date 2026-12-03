//! The caller's side: a few long-lived worker processes, each serving one
//! request at a time.
//!
//! A worker keeps its own copies of recently used documents, so the caller
//! sends only the incoming bytes. When the worker does not hold the caller's
//! state it says so, and the caller sends the changes the worker is missing,
//! or a full save. A worker that crashes, runs out of memory or overruns its
//! deadline is killed, the input is rejected, and the next request starts a
//! fresh one.
//!
//! A request waits for a worker in [`Turns`], which decides whose request a
//! free worker serves next.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader};
use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd, RawFd};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::process::{Child, Command, Stdio};
#[cfg(test)]
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, MutexGuard, mpsc};
use std::time::Duration;

use automerge::{AutoCommit, SaveOptions};

use crate::engine::{self, Key};
use crate::turns::{Job, Turns};
use crate::wire::{self, Prepare, Reply, Request};
use crate::worker;
use crate::{Applied, Dependencies, Limits, Rejected};
use tilo_lock::MutexRecover as _;

const REBUILD_PER_MIB: Duration = Duration::from_millis(250);
const ROUTES: usize = 4096;
/// How long a new worker that is still running may take to say it is ready.
/// Starting means executing this whole program again, which on a loaded
/// machine (a cold page cache, every core busy) takes seconds; a worker that
/// cannot serve exits at once and is reported as soon as it does, so only a
/// slow start ever waits this long.
const STARTUP: Duration = Duration::from_secs(30);

pub(crate) struct Pool {
    limits: Limits,
    places: Vec<Mutex<Option<Worker>>>,
    turns: Turns,
    routes: Mutex<Routes>,
    #[cfg(test)]
    full_rebuilds: AtomicUsize,
}

impl Pool {
    pub(crate) fn new(limits: Limits) -> Self {
        let count = limits.workers.max(1);
        Self {
            limits,
            places: (0..count).map(|_| Mutex::new(None)).collect(),
            turns: Turns::new(count),
            routes: Mutex::new(Routes::default()),
            #[cfg(test)]
            full_rebuilds: AtomicUsize::new(0),
        }
    }

    pub(crate) const fn limits(&self) -> &Limits {
        &self.limits
    }

    #[cfg(test)]
    pub(crate) fn full_rebuilds(&self) -> usize {
        self.full_rebuilds.load(Ordering::Relaxed)
    }

    pub(crate) fn apply(
        &self,
        doc: &mut AutoCommit,
        incoming: &[u8],
        dependencies: Dependencies,
    ) -> Result<Applied, Rejected> {
        let key = Key::of(doc);
        let (applied, worker_at) = self.check(&key, doc, incoming, dependencies)?;
        if applied == Applied::MissingDependencies {
            return Ok(applied);
        }
        let applied = engine::apply_trusted(doc, incoming, dependencies)?;
        self.remember(Key::of(doc), worker_at);
        Ok(applied)
    }

    /// Apply `incoming` in a worker to the state `key` names, which `base`
    /// is asked for only when the worker does not hold that state: what it
    /// did, and the worker that did it, which now holds the state after.
    pub(crate) fn check(
        &self,
        key: &Key,
        base: &mut dyn Base,
        incoming: &[u8],
        dependencies: Dependencies,
    ) -> Result<(Applied, usize), Rejected> {
        let mut next = if key.complete_heads().is_some() {
            Next::Cached
        } else {
            #[cfg(test)]
            self.full_rebuilds.fetch_add(1, Ordering::Relaxed);
            Next::Full(full_save(base.base()?))
        };
        let rebuilt = match &next {
            Next::Full(saved) => saved.len(),
            Next::Cached | Next::After(..) => 0,
        };
        let preferred = self.routes.lock_recover().get(key);
        let mut worker = self.turn(Job {
            caller: crate::Caller::current().0,
            bytes: incoming.len().saturating_add(rebuilt),
            preferred,
        })?;
        let worker_at = worker.at;
        loop {
            let (prepare, trusted) = match &next {
                Next::Cached => (Prepare::Cached, 0),
                Next::After(from, delta) => (
                    Prepare::After {
                        from: from.clone(),
                        delta,
                    },
                    delta.len(),
                ),
                Next::Full(saved) => (Prepare::Full(saved), saved.len()),
            };
            let request = Request::Apply {
                key: key.clone(),
                dependencies,
                prepare,
                incoming,
            };
            match self.call(&mut worker.held, &request, trusted, incoming.len())? {
                Reply::Uncached(cached) => {
                    next = match next {
                        Next::Cached => {
                            if let Some((from, delta)) = catch_up(base.base()?, &cached) {
                                Next::After(from, delta)
                            } else {
                                #[cfg(test)]
                                self.full_rebuilds.fetch_add(1, Ordering::Relaxed);
                                Next::Full(full_save(base.base()?))
                            }
                        }
                        Next::After(..) => {
                            #[cfg(test)]
                            self.full_rebuilds.fetch_add(1, Ordering::Relaxed);
                            Next::Full(full_save(base.base()?))
                        }
                        Next::Full(_) => return Err(Rejected::Crashed),
                    };
                }
                Reply::Invalid(message) => return Err(Rejected::Invalid(message)),
                // Only a load is answered with this.
                Reply::Loaded(_) => return Err(Rejected::Crashed),
                Reply::Applied(Applied::MissingDependencies) => {
                    return Ok((Applied::MissingDependencies, worker_at));
                }
                Reply::Applied(applied) => {
                    drop(worker);
                    self.remember(key.clone(), worker_at);
                    return Ok((applied, worker_at));
                }
            }
        }
    }

    pub(crate) fn load(&self, bytes: &[u8]) -> Result<AutoCommit, Rejected> {
        let mut worker = self.turn(Job {
            caller: crate::Caller::current().0,
            bytes: bytes.len(),
            preferred: None,
        })?;
        let worker_at = worker.at;
        match self.call(
            &mut worker.held,
            &Request::Load { incoming: bytes },
            0,
            bytes.len(),
        )? {
            Reply::Loaded(hashes) => {
                drop(worker);
                // The worker rebuilt and hashed every change, and checked
                // the result against the heads `bytes` store; this load takes
                // its hashes rather than doing that a second time.
                let mut doc = engine::load_validated(bytes, &hashes)?;
                self.remember(Key::of(&mut doc), worker_at);
                Ok(doc)
            }
            Reply::Invalid(message) => Err(Rejected::Invalid(message)),
            Reply::Applied(_) | Reply::Uncached(_) => Err(Rejected::Crashed),
        }
    }

    /// Wait for `job`'s turn at a worker.
    fn turn(&self, job: Job) -> Result<Turn<'_>, Rejected> {
        let at = self.turns.take(job);
        let Some(place) = self.places.get(at) else {
            self.turns.release(at, false);
            return Err(Rejected::Crashed);
        };
        Ok(Turn {
            turns: &self.turns,
            at,
            held: place.lock_recover(),
        })
    }

    pub(crate) fn remember(&self, key: Key, worker_at: usize) {
        if key.complete_heads().is_some() {
            self.routes.lock_recover().insert(key, worker_at);
        }
    }

    fn call(
        &self,
        place: &mut Option<Worker>,
        request: &Request<'_>,
        trusted_bytes: usize,
        untrusted_bytes: usize,
    ) -> Result<Reply, Rejected> {
        let deadline = deadline(&self.limits, trusted_bytes, untrusted_bytes);
        let mut frame = Some(request.encode());
        let mut retried = false;
        loop {
            if place.as_mut().is_some_and(Worker::exited) {
                *place = None;
            }
            if place.is_none() {
                *place = Some(Worker::spawn(&self.limits)?);
            }
            let worker = place.as_mut().ok_or(Rejected::Crashed)?;
            let frame = frame.take().unwrap_or_else(|| request.encode());
            match worker.call(frame, deadline) {
                Ok(reply) => return Ok(reply),
                Err(error) => {
                    let idle = place.take().is_some_and(Worker::kill_after_idle);
                    if idle && !retried && error == Rejected::Crashed {
                        retried = true;
                        continue;
                    }
                    return Err(error);
                }
            }
        }
    }
}

/// A worker given to one request ([`Pool::turn`]) until it is dropped.
struct Turn<'a> {
    turns: &'a Turns,
    at: usize,
    held: MutexGuard<'a, Option<Worker>>,
}

impl Drop for Turn<'_> {
    fn drop(&mut self) {
        self.turns.release(self.at, self.held.is_some());
    }
}

/// How long a request may take: [`Limits::timeout`], plus time for a full
/// save the worker rebuilds from and for the untrusted input it decodes.
fn deadline(limits: &Limits, trusted_bytes: usize, untrusted_bytes: usize) -> Duration {
    limits
        .timeout
        .saturating_add(REBUILD_PER_MIB.mul_f64(mib(trusted_bytes)))
        .saturating_add(limits.timeout_per_mib.mul_f64(mib(untrusted_bytes)))
}

#[expect(
    clippy::cast_precision_loss,
    reason = "a deadline needs no more precision than f64 gives"
)]
fn mib(bytes: usize) -> f64 {
    bytes as f64 / (1024.0 * 1024.0)
}

#[derive(Default)]
struct Routes {
    entries: HashMap<Key, (usize, u64)>,
    tick: u64,
}

impl Routes {
    fn get(&mut self, key: &Key) -> Option<usize> {
        self.tick = self.tick.saturating_add(1);
        let tick = self.tick;
        self.entries.get_mut(key).map(|(worker_at, used)| {
            *used = tick;
            *worker_at
        })
    }

    fn insert(&mut self, key: Key, worker_at: usize) {
        self.tick = self.tick.saturating_add(1);
        if self.entries.len() >= ROUTES && !self.entries.contains_key(&key) {
            let mut used: Vec<u64> = self.entries.values().map(|(_, used)| *used).collect();
            let cut = used.len() / 4;
            let (_, oldest, _) = used.select_nth_unstable(cut);
            let oldest = *oldest;
            self.entries.retain(|_, (_, used)| *used > oldest);
        }
        self.entries.insert(key, (worker_at, self.tick));
    }
}

/// What a worker that lacks the caller's state is sent next.
enum Next {
    Cached,
    After(Key, Vec<u8>),
    Full(Vec<u8>),
}

/// The caller's document at the state a request names, asked for only when
/// the worker does not hold that state.
pub(crate) trait Base {
    fn base(&mut self) -> Result<&mut AutoCommit, Rejected>;
}

impl Base for AutoCommit {
    fn base(&mut self) -> Result<&mut AutoCommit, Rejected> {
        Ok(self)
    }
}

fn full_save(doc: &mut AutoCommit) -> Vec<u8> {
    doc.save_with_options(SaveOptions {
        deflate: false,
        retain_orphans: true,
    })
}

fn catch_up(doc: &mut AutoCommit, cached: &[Key]) -> Option<(Key, Vec<u8>)> {
    cached.iter().find_map(|key| {
        let heads = key.complete_heads()?;
        heads
            .iter()
            .all(|hash| doc.get_change_meta_by_hash(hash).is_some())
            .then(|| (key.clone(), doc.save_after(&heads)))
    })
}

struct Worker {
    child: Child,
    requests: mpsc::Sender<Vec<u8>>,
    replies: mpsc::Receiver<io::Result<Vec<u8>>>,
}

impl Worker {
    fn spawn(limits: &Limits) -> Result<Self, Rejected> {
        let command = command(limits);
        let (request_read, request_write) = pipe().map_err(unavailable)?;
        let (reply_read, reply_write) = pipe().map_err(unavailable)?;
        let child = spawn_with(command, request_read, reply_write, limits.memory_bytes)
            .map_err(unavailable)?;
        let (requests, outgoing) = mpsc::channel::<Vec<u8>>();
        let mut writer = File::from(request_write);
        std::thread::Builder::new()
            .name("automerge-isolate-writer".into())
            .spawn(move || {
                for frame in outgoing {
                    if wire::write_frame(&mut writer, &frame).is_err() {
                        break;
                    }
                }
            })
            .map_err(unavailable)?;
        let (incoming, replies) = mpsc::channel();
        let mut reader = BufReader::new(File::from(reply_read));
        std::thread::Builder::new()
            .name("automerge-isolate-reader".into())
            .spawn(move || {
                loop {
                    let frame = match wire::read_frame(&mut reader, wire::MAX_REPLY_BYTES) {
                        Ok(Some(frame)) => Ok(frame),
                        Ok(None) => Err(io::ErrorKind::UnexpectedEof.into()),
                        Err(error) => Err(error),
                    };
                    let done = frame.is_err();
                    if incoming.send(frame).is_err() || done {
                        break;
                    }
                }
            })
            .map_err(unavailable)?;
        let worker = Self {
            child,
            requests,
            replies,
        };
        match worker.replies.recv_timeout(STARTUP) {
            Ok(Ok(frame)) if frame == wire::READY => Ok(worker),
            // It started, but could not confine itself and said why.
            Ok(Ok(frame)) => {
                worker.kill();
                Err(Rejected::Unavailable(format!(
                    "automerge worker {}",
                    String::from_utf8_lossy(&frame)
                )))
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                worker.kill();
                Err(Rejected::Unavailable(format!(
                    "automerge worker did not say it was ready within {STARTUP:?}"
                )))
            }
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                worker.kill();
                Err(Rejected::Unavailable(not_serving()))
            }
        }
    }

    fn call(&self, frame: Vec<u8>, deadline: Duration) -> Result<Reply, Rejected> {
        self.requests.send(frame).map_err(|_| Rejected::Crashed)?;
        match self.replies.recv_timeout(deadline) {
            Ok(Ok(frame)) => Reply::decode(&frame).ok_or(Rejected::Crashed),
            Ok(Err(_)) | Err(mpsc::RecvTimeoutError::Disconnected) => Err(Rejected::Crashed),
            Err(mpsc::RecvTimeoutError::Timeout) => Err(Rejected::TimedOut),
        }
    }

    fn kill(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }

    fn exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }

    /// Kill the worker if it still runs, and say whether it had instead
    /// ended itself for being idle.
    fn kill_after_idle(mut self) -> bool {
        let _ = self.child.kill();
        self.child
            .wait()
            .is_ok_and(|status| status.signal() == Some(libc::SIGALRM))
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn command(limits: &Limits) -> Command {
    let mut command = match crate::WORKER_PROGRAM.get() {
        Some(program) => Command::new(program),
        None => Command::new("/proc/self/exe"),
    };
    command
        .args(crate::worker_args())
        .env(
            worker::ENV,
            worker::Config {
                documents: limits.max_documents,
                cache_bytes: limits.cache_bytes,
                idle_seconds: limits.idle.as_secs().max(1),
            }
            .encode(),
        )
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::inherit());
    // A worker serves for minutes and takes in document after document, so its data segment must
    // not keep the high-water of every large block it ever held: glibc raises its mmap threshold
    // each time a large block is freed, and blocks at or below the raised threshold then come
    // from the segment, which can only shrink from its top. Free space trapped below a live
    // document stays counted against the worker's heap ceiling ([`Limits::memory_bytes`]) while
    // the live heap is small, until a document the size of a change no longer fits. Fixed
    // thresholds keep a block the size of a change or a document in a mapping of its own, freed
    // with it, so the ceiling bounds what the worker holds; one arena keeps a thread from
    // reserving a heap of its own. These are glibc's tunables; another allocator ignores them.
    #[cfg(target_env = "gnu")]
    command
        .env("MALLOC_MMAP_THRESHOLD_", "131072")
        .env("MALLOC_TRIM_THRESHOLD_", "131072")
        .env("MALLOC_ARENA_MAX", "1");
    command
}

fn not_serving() -> String {
    "this executable does not serve automerge workers: call \
     `tilo_automerge_isolate::dispatch_early()` at the top of `main`, or add \
     `tilo_automerge_isolate::test_worker!();` to a test crate"
        .to_owned()
}

#[expect(clippy::needless_pass_by_value, reason = "used as a map_err adapter")]
fn unavailable(error: io::Error) -> Rejected {
    Rejected::Unavailable(error.to_string())
}

/// A close-on-exec pipe whose ends are numbered above the worker's fixed
/// descriptors, so moving them into place never overwrites one another.
fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0 as RawFd; 2];
    // SAFETY: `fds` has room for the two descriptors pipe2 writes.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: pipe2 succeeded, so both are open descriptors we now own.
    let (read, write) = unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) };
    Ok((above_fixed(read)?, above_fixed(write)?))
}

fn above_fixed(fd: OwnedFd) -> io::Result<OwnedFd> {
    let minimum = worker::REPLY_FD.saturating_add(1);
    if fd.as_raw_fd() >= minimum {
        return Ok(fd);
    }
    // SAFETY: F_DUPFD_CLOEXEC on an open descriptor returns a new one.
    let moved = unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_DUPFD_CLOEXEC, minimum) };
    if moved < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: fcntl returned a fresh descriptor we own.
    Ok(unsafe { OwnedFd::from_raw_fd(moved) })
}

/// The CPUs a thread may run on, as the worker it starts must: a worker verifies
/// what its caller's side sent, so it runs where that side's work runs.
#[cfg(target_os = "linux")]
pub(crate) mod affinity {
    use std::io;

    /// The most CPUs a mask holds: the `CPU_SETSIZE` of libc's `cpu_set_t`.
    pub(crate) const WORDS: usize = 16;

    /// The CPUs this thread may run on.
    pub(crate) fn allowed() -> io::Result<[u64; WORDS]> {
        let mut mask = [0_u64; WORDS];
        // SAFETY: `mask` is a cpu_set_t's worth of bits for the call to fill.
        let filled = unsafe {
            libc::sched_getaffinity(0, std::mem::size_of_val(&mask), mask.as_mut_ptr().cast())
        };
        if filled != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(mask)
    }

    /// Run this thread, or a child just forked from it, on `mask`'s CPUs.
    pub(crate) fn set(mask: &[u64; WORDS]) -> io::Result<()> {
        // SAFETY: `mask` is a cpu_set_t's worth of bits naming CPUs it may run on.
        let pinned = unsafe {
            libc::sched_setaffinity(0, std::mem::size_of_val(mask), mask.as_ptr().cast())
        };
        if pinned != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}

/// Spawn `command` with the request pipe on descriptor 3, the reply pipe on
/// descriptor 4, no core dumps, and its heap capped at `memory_bytes`.
///
/// Workers are spawned from one long-lived thread: the kernel delivers the
/// parent-death signal when the spawning *thread* exits, and callers' threads
/// come and go.
fn spawn_with(
    mut command: Command,
    request_read: OwnedFd,
    reply_write: OwnedFd,
    memory_bytes: u64,
) -> io::Result<Child> {
    let (request, reply) = (request_read.as_raw_fd(), reply_write.as_raw_fd());
    // A worker runs on its caller's CPUs: the shared spawner thread forks it,
    // and a fork inherits the forking thread's set, which is every side's that
    // asks for a worker.
    #[cfg(target_os = "linux")]
    let cpus = affinity::allowed().ok();
    // SAFETY: the closure runs between fork and exec and only makes
    // async-signal-safe system calls on descriptors this process owns.
    unsafe {
        command.pre_exec(move || {
            #[cfg(target_os = "linux")]
            if let Some(cpus) = &cpus {
                affinity::set(cpus)?;
            }
            if libc::dup2(request, worker::REQUEST_FD) < 0
                || libc::dup2(reply, worker::REPLY_FD) < 0
            {
                return Err(io::Error::last_os_error());
            }
            for (resource, value) in [(libc::RLIMIT_CORE, 0), (libc::RLIMIT_DATA, memory_bytes)] {
                let limit = libc::rlimit {
                    rlim_cur: value,
                    rlim_max: value,
                };
                if libc::setrlimit(resource, &raw const limit) != 0 {
                    return Err(io::Error::last_os_error());
                }
            }
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            // An ending sent to the caller's whole process group (a session
            // stopping) must not end the worker before its caller: the caller
            // still applies input while it shuts down, and a dead worker
            // refuses all of it. The worker ends with its caller instead.
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                if libc::signal(signal, libc::SIG_IGN) == libc::SIG_ERR {
                    return Err(io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let child = spawner().spawn(command)?;
    drop((request_read, reply_write));
    Ok(child)
}

type SpawnJob = (Command, mpsc::Sender<io::Result<Child>>);

struct Spawner(Mutex<mpsc::Sender<SpawnJob>>);

impl Spawner {
    fn spawn(&self, command: Command) -> io::Result<Child> {
        let (reply, result) = mpsc::channel();
        self.0
            .lock_recover()
            .send((command, reply))
            .map_err(|_| io::Error::other("worker spawner stopped"))?;
        result
            .recv()
            .map_err(|_| io::Error::other("worker spawner stopped"))?
    }
}

fn spawner() -> &'static Spawner {
    static SPAWNER: std::sync::OnceLock<Spawner> = std::sync::OnceLock::new();
    SPAWNER.get_or_init(|| {
        let (jobs, queue) = mpsc::channel::<SpawnJob>();
        let _ = std::thread::Builder::new()
            .name("automerge-isolate-spawner".into())
            .spawn(move || {
                for (mut command, reply) in queue {
                    let _ = reply.send(command.spawn());
                }
            });
        Spawner(Mutex::new(jobs))
    })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        reason = "the records' sizes and the noise's bytes are the test's own arithmetic"
    )]

    use automerge::transaction::Transactable as _;

    use super::*;
    use crate::wire::Escape;

    fn limits() -> Limits {
        Limits {
            workers: 1,
            timeout: tilo_test_env::hang_bound(),
            ..Limits::default()
        }
    }

    fn status_line(pid: u32, field: &str) -> String {
        let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
        status
            .lines()
            .find_map(|line| line.strip_prefix(field))
            .expect("the field is in /proc/<pid>/status")
            .trim()
            .to_owned()
    }

    /// The CPUs a `Cpus_allowed_list` line names, as plain numbers.
    #[cfg(target_os = "linux")]
    fn listed_cpus(line: &str) -> Vec<usize> {
        let mut cpus = Vec::new();
        for part in line.trim().split(',') {
            let (first, last) = part.split_once('-').map_or((part, part), |(a, b)| (a, b));
            let (Ok(first), Ok(last)) =
                (first.trim().parse::<usize>(), last.trim().parse::<usize>())
            else {
                panic!("{line:?} does not name CPUs");
            };
            for cpu in first..=last {
                cpus.push(cpu);
            }
        }
        cpus
    }

    /// A worker verifies what its caller's side sent, so it runs on the CPUs that
    /// side's thread runs on, never the set of the spawner both sides share.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_worker_runs_on_the_cpus_of_the_thread_that_asked() {
        use super::affinity;
        let before = affinity::allowed().expect("this thread says which CPUs it may run on");
        let allowed: Vec<usize> = (0..affinity::WORDS.saturating_mul(64))
            .filter(|cpu| {
                let (word, bit) = (cpu / 64, cpu % 64);
                before[word]
                    & 1_u64
                        .checked_shl(u32::try_from(bit).unwrap_or(0))
                        .unwrap_or(0)
                    != 0
            })
            .collect();
        assert!(
            allowed.len() >= 2,
            "the worker needs one of the two CPUs this test asks for, and the thread may run on {allowed:?}"
        );
        let want = vec![allowed[0], allowed[allowed.len().saturating_sub(1)]];
        let mut mask = [0_u64; affinity::WORDS];
        for &cpu in &want {
            let (word, bit) = (cpu / 64, cpu % 64);
            mask[word] |= 1_u64
                .checked_shl(u32::try_from(bit).unwrap_or(0))
                .unwrap_or(0);
        }
        affinity::set(&mask).expect("this thread runs on the CPUs the worker should");
        let worker = Worker::spawn(&limits()).expect("a worker starts");
        let pid = worker.child.id();
        let listed = listed_cpus(&status_line(pid, "Cpus_allowed_list:"));
        drop(worker);
        affinity::set(&before).expect("this thread runs on the CPUs it did before");
        assert_eq!(
            listed, want,
            "the worker inherited the spawner's CPUs, not the caller's"
        );
    }

    /// A document's base and the dependent changes that write `size` bytes of `part`-sized values
    /// into it, as a sealed record's history opens to a worker.
    fn sealed_record(size: usize, part: usize, seed: u64) -> (Vec<u8>, Vec<u8>) {
        /// Test-only noise, so a value does not compress.
        fn noise(len: usize, seed: u64) -> Vec<u8> {
            let mut state = seed | 1;
            (0..len)
                .map(|_| {
                    state ^= state << 13;
                    state ^= state >> 7;
                    state ^= state << 17;
                    state as u8
                })
                .collect()
        }
        let mut doc = AutoCommit::new();
        doc.put(automerge::ROOT, "value", "base").unwrap();
        doc.commit();
        let base = doc.save();
        let parts = size.div_ceil(part);
        let mut history = Vec::new();
        for index in 0..parts {
            let heads = doc.get_heads();
            let len = if index + 1 == parts {
                size - (parts - 1) * part
            } else {
                part
            };
            doc.put(
                automerge::ROOT,
                format!("p{seed}-{index}"),
                noise(len, seed.wrapping_mul(31).wrapping_add(index as u64)),
            )
            .unwrap();
            doc.commit();
            history.extend(doc.save_after(&heads));
        }
        (base, history)
    }

    tilo_test_env::scenario! {
        fn a_pool_times_routes_and_replaces_its_workers;

        phase the_deadline_grows_with_the_input;
        {
            let limits = Limits::default();
            let mib = 1024 * 1024;
            assert_eq!(deadline(&limits, 0, 0), limits.timeout);
            assert_eq!(
                deadline(&limits, 0, 3 * mib),
                limits.timeout + limits.timeout_per_mib * 3
            );
            assert_eq!(
                deadline(&limits, 4 * mib, 0),
                limits.timeout + REBUILD_PER_MIB * 4
            );
        }

        phase routes_forget_the_least_recently_used_states_not_all;
        {
            let mut routes = Routes::default();
            let key = |n: usize| Key::from_bytes(n.to_le_bytes().to_vec());
            routes.insert(key(0), 1);
            for n in 1..ROUTES {
                routes.insert(key(n), 0);
            }
            // Touch the first state so it is the most recently used.
            assert_eq!(routes.get(&key(0)), Some(1));
            routes.insert(key(ROUTES), 0);
            assert_eq!(routes.get(&key(0)), Some(1), "a live route was dropped");
            assert_eq!(routes.get(&key(ROUTES)), Some(0));
            assert!(routes.get(&key(1)).is_none(), "the oldest route was kept");
            assert!(routes.entries.len() > ROUTES / 2);
        }

        phase an_idle_worker_exits_and_the_next_request_starts_another;
        {
            let pool = Pool::new(Limits {
                idle: Duration::from_secs(1),
                ..limits()
            });
            let mut doc = AutoCommit::new();
            doc.put(automerge::ROOT, "k", 1).unwrap();
            doc.commit();
            let mut first = pool.load(&doc.save()).unwrap();
            let pid = (pool.places[0]).lock_recover().as_ref().unwrap().child.id();
            tilo_test_env::wait_until(format!("idle worker {pid} to exit"), || {
                (pool.places[0]).lock_recover().as_mut().unwrap().exited()
            });
            let mut remote = first.fork();
            remote.put(automerge::ROOT, "k", 2).unwrap();
            remote.commit();
            let change = remote.save_after(&doc.get_heads());
            assert_eq!(
                pool.apply(&mut doc, &change, Dependencies::RequireComplete),
                Ok(Applied::Changed(true))
            );
        }

        phase a_worker_that_died_idle_while_the_request_was_sent_is_replaced;
        {
            let pool = Pool::new(limits());
            let mut doc = AutoCommit::new();
            doc.put(automerge::ROOT, "k", 1).unwrap();
            doc.commit();
            pool.load(&doc.save()).unwrap();
            let mut worker = (pool.places[0]).lock_recover().take().unwrap();
            let pid = libc::pid_t::try_from(worker.child.id()).unwrap();
            // SAFETY: signalling our own child.
            unsafe { libc::kill(pid, libc::SIGALRM) };
            tilo_test_env::wait_until("the signalled worker to exit", || worker.exited());
            *(pool.places[0]).lock_recover() = Some(worker);
            assert!(pool.load(&doc.save()).is_ok());
        }

        phase a_worker_outlives_an_ending_sent_to_its_callers_group;
        {
            let worker = Worker::spawn(&limits()).unwrap();
            let pid = libc::pid_t::try_from(worker.child.id()).unwrap();
            for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
                // SAFETY: signalling our own child.
                unsafe { libc::kill(pid, signal) };
            }
            let mut doc = AutoCommit::new();
            doc.put(automerge::ROOT, "k", 1).unwrap();
            doc.commit();
            assert!(matches!(
                worker.call(Request::Load { incoming: &doc.save() }.encode(), STARTUP),
                Ok(Reply::Loaded(_))
            ));
        }

        phase isolate_load_avoids_a_full_rebuild_on_the_next_change;
        {
            let pool = Pool::new(Limits {
                workers: 2,
                ..limits()
            });
            let mut seeded = AutoCommit::new();
            for i in 0..32 {
                seeded
                    .put(automerge::ROOT, format!("seed{i}"), i64::from(i))
                    .unwrap();
                seeded.commit();
            }
            let saved = seeded.save();

            let mut warm = pool.load(&saved).unwrap();
            let before_warm = pool.full_rebuilds();
            let mut remote = warm.fork();
            remote.put(automerge::ROOT, "warm", 1).unwrap();
            remote.commit();
            let change = remote.save_after(&warm.get_heads());
            assert_eq!(
                pool.apply(&mut warm, &change, Dependencies::RequireComplete),
                Ok(Applied::Changed(true))
            );
            assert_eq!(
                pool.full_rebuilds(),
                before_warm,
                "Pool::load must leave the document warm for the next change"
            );

            let mut cold = AutoCommit::load(&saved).unwrap();
            let before_cold = pool.full_rebuilds();
            let mut remote = cold.fork();
            remote.put(automerge::ROOT, "cold", 1).unwrap();
            remote.commit();
            let change = remote.save_after(&cold.get_heads());
            assert_eq!(
                pool.apply(&mut cold, &change, Dependencies::RequireComplete),
                Ok(Applied::Changed(true))
            );
            assert!(
                pool.full_rebuilds() > before_cold,
                "a document never seen by a worker must still rebuild once from a full save"
            );
        }

        phase a_worker_keeps_the_heap_it_holds_not_the_high_water_of_its_documents;
        {
            // The heap ceiling bounds the data segment, and glibc raises its mmap threshold each
            // time a large block is freed: blocks at or below the raised threshold then come from
            // the segment, whose free space below a live document cannot be given back, and the
            // segment keeps the high-water of every large document the worker took in. The worker
            // serves for minutes, so that high-water reaches the ceiling while the heap it holds
            // is small; a block the size of a change then fails to allocate.
            let pool = Pool::new(limits());
            for round in 0..20usize {
                let size = (10 + (round * 7) % 20) << 20;
                let (base, history) = sealed_record(size, 1 << 20, round as u64);
                let mut doc = AutoCommit::load(&base).unwrap();
                assert_eq!(
                    pool.apply(&mut doc, &history, Dependencies::RequireComplete),
                    Ok(Applied::Changed(true)),
                    "the {size}-byte record of round {round}"
                );
            }
            let pid = (pool.places[0]).lock_recover().as_ref().unwrap().child.id();
            let vmdata = status_line(pid, "VmData:");
            let held = vmdata
                .strip_suffix(" kB")
                .and_then(|kib| kib.parse::<u64>().ok())
                .expect("VmData is in kB");
            assert!(
                held < 200 * 1024,
                "the worker's data segment held {held} KiB after documents of at most 29 MiB"
            );
        }
    }

    fn collaborated() -> AutoCommit {
        let mut ada = AutoCommit::new()
            .with_actor(automerge::ActorId::from(vec![0xa1; 16]))
            .with_author(Some(automerge::Author::from(b"ada".to_vec())));
        let text = ada
            .put_object(automerge::ROOT, "body", automerge::ObjType::Text)
            .unwrap();
        ada.commit();
        let mut bo = ada
            .fork()
            .with_actor(automerge::ActorId::from(vec![0xb2; 16]));
        for i in 0..24_usize {
            let (writer, other) = if i % 3 == 0 {
                (&mut bo, &mut ada)
            } else {
                (&mut ada, &mut bo)
            };
            writer.splice_text(&text, 0, 0, &format!("w{i} ")).unwrap();
            writer
                .put(automerge::ROOT, "last", i64::try_from(i).unwrap())
                .unwrap();
            writer.commit();
            if i % 5 == 4 {
                tilo_automerge::ApplyIncoming::merge_incoming(other, writer).unwrap();
            }
        }
        bo.put(automerge::ROOT, "bo", true).unwrap();
        bo.commit();
        tilo_automerge::ApplyIncoming::merge_incoming(&mut ada, &mut bo).unwrap();
        ada
    }

    tilo_test_env::scenario! {
        fn a_confined_worker_answers_loads_and_applies;

        phase a_ready_worker_is_already_confined_and_still_admits;
        {
            let worker = Worker::spawn(&limits()).unwrap();
            let pid = worker.child.id();
            // 2 = a seccomp filter is installed.
            assert_eq!(status_line(pid, "Seccomp:"), "2");
            assert_eq!(status_line(pid, "NoNewPrivs:"), "1");
            let mut doc = AutoCommit::new();
            doc.put(automerge::ROOT, "k", "v").unwrap();
            let saved = doc.save();
            let reply = worker.call(Request::Load { incoming: &saved }.encode(), STARTUP);
            assert!(matches!(reply, Ok(Reply::Loaded(ref hashes)) if *hashes == doc.get_heads()));
        }

        phase incomplete_keys_never_authorize_a_cached_worker_queue;
        {
            let worker = Worker::spawn(&limits()).unwrap();
            let mut base = AutoCommit::new();
            base.put(automerge::ROOT, "seed", "committed").unwrap();
            base.commit();
            let dependency = base.get_heads();
            let committed = full_save(&mut base);
            let mut queued = Vec::new();
            for value in ["first original queue", "different original queue"] {
                let mut branch = base.fork();
                branch.put(automerge::ROOT, "queued", value).unwrap();
                branch.commit();
                let orphan = branch.save_after(&dependency);
                let mut doc = AutoCommit::new();
                // Locally generated valid bytes: this prepares the caller's state,
                // not a substitute for the actual confined-worker request below.
                assert_eq!(
                    engine::apply_trusted(&mut doc, &orphan, Dependencies::RetainOrphans),
                    Ok(Applied::Changed(false))
                );
                assert_eq!(doc.get_missing_deps(&[]), dependency);
                let saved = full_save(&mut doc);
                assert!(matches!(
                    worker.call(Request::Load { incoming: &saved }.encode(), STARTUP),
                    Ok(Reply::Loaded(_))
                ));
                queued.push((doc, saved));
            }
            assert_ne!(queued[0].1, queued[1].1, "different queued changes");
            let key = Key::of(&mut queued[0].0);
            assert_eq!(key, Key::of(&mut queued[1].0));
            assert!(key.complete_heads().is_none());
            let reply = worker.call(
                Request::Apply {
                    key: key.clone(),
                    dependencies: Dependencies::RequireComplete,
                    prepare: Prepare::Cached,
                    incoming: &committed,
                }
                .encode(),
                STARTUP,
            );
            assert!(
                matches!(reply, Ok(Reply::Uncached(ref keys)) if keys.iter().all(|key| key.complete_heads().is_some())),
                "an incomplete state cannot authorize cached worker acceptance"
            );
            assert!(matches!(
                worker.call(
                    Request::Apply {
                        key,
                        dependencies: Dependencies::RequireComplete,
                        prepare: Prepare::Full(&queued[0].1),
                        incoming: &committed,
                    }
                    .encode(),
                    STARTUP,
                ),
                Ok(Reply::Applied(Applied::Changed(true)))
            ));
            assert_eq!(
                engine::apply_trusted(&mut queued[0].0, &committed, Dependencies::RequireComplete),
                Ok(Applied::Changed(true))
            );
            assert!(matches!(
                worker.call(
                    Request::Apply {
                        key: Key::of(&mut queued[0].0),
                        dependencies: Dependencies::RequireComplete,
                        prepare: Prepare::Cached,
                        incoming: &[],
                    }
                    .encode(),
                    STARTUP,
                ),
                Ok(Reply::Applied(Applied::Changed(false)))
            ));
        }

        phase a_path_or_socket_syscall_is_refused_or_kills_the_worker;
        {
            // The caller itself may do both, so only the sandbox can refuse them.
            assert!(std::fs::File::open("/proc/self/status").is_ok());
            assert!(std::os::unix::net::UnixStream::pair().is_ok());

            let worker = Worker::spawn(&limits()).unwrap();
            let reply = worker.call(Request::Escape(Escape::Open).encode(), STARTUP);
            let message = match reply {
                Ok(Reply::Invalid(message)) => message,
                _ => String::new(),
            };
            assert!(
                message.contains("os error 1"),
                "open not refused: {message:?}"
            );
            let reply = worker.call(Request::Load { incoming: &[] }.encode(), STARTUP);
            assert!(matches!(reply, Ok(Reply::Loaded(_))));

            let mut worker = Worker::spawn(&limits()).unwrap();
            let reply = worker.call(Request::Escape(Escape::Socket).encode(), STARTUP);
            assert!(
                matches!(reply, Err(Rejected::Crashed)),
                "socket was allowed"
            );
            let status = worker.child.wait().unwrap();
            assert_eq!(status.signal(), Some(libc::SIGSYS), "{status}");

            let pool = Pool::new(limits());
            let mut doc = AutoCommit::new();
            doc.put(automerge::ROOT, "after", 1).unwrap();
            assert!(pool.load(&doc.save()).is_ok());
        }

        phase a_load_hands_the_caller_the_hashes_its_own_load_takes;
        {
            let mut doc = collaborated();
            assert_eq!(doc.get_heads().len(), 2, "concurrent heads");
            let saved = doc.save();
            let worker = Worker::spawn(&limits()).unwrap();
            let reply = worker.call(Request::Load { incoming: &saved }.encode(), STARTUP);
            let Ok(Reply::Loaded(hashes)) = reply else {
                panic!("a load is answered with its hashes");
            };
            let mut reference = engine::load(&saved).unwrap();
            assert_eq!(hashes, reference.document().change_hashes());
            assert_eq!(hashes.len(), doc.get_changes(&[]).len());

            let mut validated = engine::load_validated(&saved, &hashes).unwrap();
            assert_eq!(validated.get_heads(), reference.get_heads());
            assert_eq!(
                validated.document().change_hashes(),
                reference.document().change_hashes()
            );
            let changes = |doc: &mut AutoCommit| {
                doc.get_changes(&[])
                    .iter()
                    .map(|change| (change.hash(), change.max_op(), change.raw_bytes().to_vec()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(changes(&mut validated), changes(&mut reference));
            assert_eq!(validated.save(), reference.save());

            let pool = Pool::new(limits());
            let mut admitted = pool.load(&saved).unwrap();
            assert_eq!(changes(&mut admitted), changes(&mut reference));
            assert_eq!(admitted.save(), reference.save());
        }

        phase input_that_is_not_one_document_chunk_loads_without_hashes;
        {
            let mut doc = collaborated();
            let heads = doc.get_heads();
            let mut saved = doc.save();
            let mut remote = doc.fork();
            remote.put(automerge::ROOT, "after", 1).unwrap();
            remote.commit();
            saved.extend(remote.save_after(&heads));
            let worker = Worker::spawn(&limits()).unwrap();
            let reply = worker.call(Request::Load { incoming: &saved }.encode(), STARTUP);
            assert!(
                matches!(reply, Ok(Reply::Loaded(ref hashes)) if hashes.is_empty()),
                "no hashes for a document chunk with more after it"
            );
            let pool = Pool::new(limits());
            let mut admitted = pool.load(&saved).unwrap();
            assert_eq!(admitted.get_heads(), remote.get_heads());
            assert_eq!(admitted.save(), engine::load(&saved).unwrap().save());
        }
    }
}
