//! Whether the compositor's main loop is still turning, answered from outside it.
//! A control client's requests are executed on the loop, so a deadlocked loop
//! answers nothing and the client sees only a timeout. This answers on its own
//! threads instead, at `<control socket>.live`: one JSON object per line, where
//! `{"op":"heartbeat","budget_ms":500}` asks the loop to acknowledge a wake and
//! answers `{"alive":{..}}` or, past the budget, `{"stalled":{..}}` with every
//! thread's state, wait channel and backtraces; `threads` answers whatever the
//! loop is doing, and the `main_thread_files` ops arm and read the path audit.
//! It exists only where the compositor honours its developer overrides.
//! It is its own crate, below the compositor, so a compositor change does not
//! rebuild it and its tests run on their own. Linux only.
#![cfg(target_os = "linux")]

use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{BufReader, Write as _};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

use calloop::LoopHandle;
use parking_lot::{Condvar, Mutex};
use serde::{Deserialize, Serialize};

mod capture;
pub mod main_thread_files;
pub mod symtab;
mod wake_trace;
pub mod watchdog;

pub use main_thread_files::{FileWalk, STORAGE_WAIT};

pub use wake_trace::record as trace_wake;

/// Removes the socket it names once the server that bound it is gone.
struct UnlinkOnDrop(PathBuf);

impl Drop for UnlinkOnDrop {
    fn drop(&mut self) {
        // Errors are not actionable here — already gone, or no permission — so ignore.
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Record every storage wait the main loop is still asked for (see
/// [`tilo_files::waiting`]) in the main-thread audit, beside the paths it
/// walks: each is the loop asleep until another thread's fsync finishes.
pub fn audit_storage_waits() {
    let _ = tilo_files::waiting::observe(main_thread_files::record_storage_wait);
}

/// The suffix that turns the control socket's path into the liveness socket's.
pub const SOCKET_SUFFIX: &str = ".live";

/// The budget of a heartbeat that names none.
pub const DEFAULT_BUDGET: Duration = Duration::from_millis(500);

/// The most budget a request may ask for.
const MAX_BUDGET: Duration = Duration::from_secs(60);

/// The most bytes one request line on the liveness socket may carry:
/// [`Request`] is a closed set whose longest honest line is under 100 bytes.
const MAX_REQUEST_LINE_BYTES: usize = 4096;

/// How long a thread dump waits for the threads' answers.
const DUMP_WAIT: Duration = Duration::from_secs(2);

/// How long the file audit may keep one of the main thread's calls waiting
/// for its backtrace, the wait for any thread dump in progress included:
/// well inside half the [`DEFAULT_BUDGET`], so the audit's own hold on the
/// call never reads as a stalled main loop. A held thread answers within
/// microseconds when it answers at all, and this is only the ceiling: the
/// hold is the capture of the return addresses, and naming them happens when
/// the record is read, off the main thread.
const HELD_CAPTURE_WAIT: Duration = Duration::from_millis(100);

/// Where the liveness socket of the control socket at `control` is bound.
#[must_use]
pub fn socket_path(control: &Path) -> PathBuf {
    let mut name = control.as_os_str().to_owned();
    name.push(SOCKET_SUFFIX);
    PathBuf::from(name)
}

/// One request line.
#[derive(Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Heartbeat {
        #[serde(default)]
        budget_ms: Option<u64>,
    },
    Threads,
    ForbidMainThreadFiles,
    MainThreadFiles,
}

/// One thread of the compositor process.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThreadReport {
    pub tid: i32,
    /// The kernel's name for it (`comm`), at most 15 characters.
    pub name: String,
    /// The scheduler state letter: `R` running, `S` sleeping, `D` in an
    /// uninterruptible wait.
    pub state: String,
    /// The kernel function it sleeps in, when the kernel says.
    pub wait: String,
    /// Its symbolized backtrace, innermost frame first, or why there is none.
    pub backtrace: String,
}

impl ThreadReport {
    /// Its backtrace as one line, frames innermost first and parted by ` | `: what a log
    /// that keeps a line per event holds of the whole stack. Logged as the frames' own lines,
    /// every frame past the first lands on a line of its own that a reader filtering the log
    /// by level never sees.
    #[must_use]
    pub fn backtrace_on_one_line(&self) -> String {
        self.backtrace
            .lines()
            .map(str::trim)
            .filter(|frame| !frame.is_empty())
            .collect::<Vec<_>>()
            .join(" | ")
    }
}

/// An answer line.
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    Alive {
        /// Wakes the main loop has acknowledged since it started.
        ticks: u64,
        /// How long it took this one.
        latency_ms: f64,
        /// The main thread halfway through the budget, when it had not
        /// acknowledged by then and had used almost no CPU: a loop that
        /// blocked for a while and came back, with where it waited.
        #[serde(default)]
        halfway: Option<ThreadReport>,
    },
    Stalled {
        /// What the request allowed.
        budget_ms: u64,
        ticks: u64,
        /// CPU the main thread used while the heartbeat waited, in
        /// milliseconds. Near zero, the loop is blocked (a deadlock, a lock,
        /// I/O); near the budget it is working, just not returning: slow, or
        /// spinning.
        main_thread_cpu_ms: u64,
        /// Time the main thread spent runnable but not running, waiting for a
        /// core, while the heartbeat waited, in milliseconds. A starved loop is
        /// slow, not stopped: it will run when the machine lets it. A blocked
        /// one sleeps, and waits for no core. Zero where the kernel keeps no
        /// scheduler statistics.
        #[serde(default)]
        main_thread_starved_ms: u64,
        /// The main thread was runnable (state `R`) when the budget ran out,
        /// and halfway through it if it was sampled, without using CPU: it
        /// waits in the run queue. The kernel adds that wait to
        /// `main_thread_starved_ms` only once the thread runs again, so a
        /// thread starved for the whole budget would otherwise read as
        /// blocked.
        #[serde(default)]
        main_thread_queued: bool,
        /// Major page faults the main thread took while the heartbeat waited,
        /// counted until its thread report was written so a fault still
        /// being served at the end of the budget is included: code or a
        /// mapped file read back from disk after memory pressure evicted it.
        /// A loop blocked in those is paging, not reading a file, which a
        /// `read` would be and does not count here.
        #[serde(default)]
        main_thread_major_faults: u64,
        threads: Vec<ThreadReport>,
        /// The main thread halfway through the budget, while it was still
        /// not acknowledging and had used almost no CPU: where a blocked loop
        /// waits. The dump in `threads` comes after the budget, by when a
        /// loop that was blocked for a while may be back in its poll.
        #[serde(default)]
        halfway: Option<ThreadReport>,
    },
    Threads(Vec<ThreadReport>),
    /// The main-thread file audit is armed.
    Armed,
    /// Every path the main thread walked since the audit was armed.
    MainThreadFiles(Vec<FileWalk>),
    Err(String),
}

impl Answer {
    /// A stall in which the main thread was still making or about to make
    /// progress: it used CPU, or waited for one, for a quarter of the budget,
    /// sat in the run queue throughout, or was paging its code or a mapped
    /// file back in from disk. Slow, not hung: only a thread that did none of
    /// these is blocked.
    #[must_use]
    pub fn stalled_but_working(&self) -> bool {
        !matches!(self.stall_kind(), None | Some(StallKind::Blocked))
    }

    fn stall_kind(&self) -> Option<StallKind> {
        let Self::Stalled {
            budget_ms,
            main_thread_cpu_ms,
            main_thread_starved_ms,
            main_thread_queued,
            main_thread_major_faults,
            halfway,
            ..
        } = self
        else {
            return None;
        };
        let quarter = budget_ms / 4;
        Some(if *main_thread_cpu_ms >= quarter {
            StallKind::Busy
        } else if *main_thread_starved_ms >= quarter || *main_thread_queued {
            StallKind::Starved
        } else if *main_thread_major_faults > 0
            // Thrashing, it alternates between waiting for a page (`D`) and
            // the core it needs to take the next fault (`R`). Asleep (`S`)
            // it waits on something else: a lock, a descriptor, a child.
            && halfway.as_ref().is_none_or(|thread| thread.state != "S")
        {
            StallKind::Paging
        } else {
            StallKind::Blocked
        })
    }
}

/// What a main thread that missed its heartbeat was doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StallKind {
    Busy,
    Starved,
    Paging,
    Blocked,
}

/// What the main loop and the answering threads share.
struct Beat {
    /// Heartbeats asked for; each is a ping to the loop.
    requested: AtomicU64,
    /// Highest request whose calloop ping write has returned. Diagnostic only:
    /// acknowledgement still depends on the registered main-loop callback.
    sent: AtomicU64,
    /// Wakes the loop has acknowledged; with `acked`'s condvar the answering
    /// thread waits on it.
    acked: Mutex<u64>,
    wake: Condvar,
    /// A connection asked the loop to arm the main-thread file audit; the
    /// loop arms it at its next acknowledgement, on its own thread.
    arm_requested: std::sync::atomic::AtomicBool,
}

impl Beat {
    /// Runs on the main loop: acknowledges every heartbeat asked for so far.
    fn acknowledge(&self) {
        if self.arm_requested.swap(false, Ordering::SeqCst)
            && let Err(error) = main_thread_files::arm()
        {
            eprintln!("tilo compositor: main-thread file audit: {error}");
        }
        let upto = self.requested.load(Ordering::SeqCst);
        {
            let mut acked = self.acked.lock();
            *acked = (*acked).max(upto);
        }
        trace_wake("acknowledged", upto);
        self.wake.notify_all();
    }

    /// Ask the loop to acknowledge and wait up to `budget` for it. `halfway`
    /// runs once, without the lock held, if it has not acknowledged by half
    /// the budget.
    fn heartbeat(
        &self,
        ping: &calloop::ping::Ping,
        budget: Duration,
        mut halfway: impl FnMut(),
    ) -> Option<Duration> {
        let started = Instant::now();
        let want = self
            .requested
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1);
        trace_wake("ping-requested", want);
        ping.ping();
        self.sent.fetch_max(want, Ordering::SeqCst);
        trace_wake("ping-returned", want);
        let deadline = started.checked_add(budget)?;
        let mut half = budget
            .checked_div(2)
            .and_then(|half| started.checked_add(half));
        let mut acked = self.acked.lock();
        while *acked < want {
            let until = half.unwrap_or(deadline);
            if self.wake.wait_until(&mut acked, until).timed_out() && *acked < want {
                if half.take().is_some() {
                    trace_wake("heartbeat-halfway", want);
                    parking_lot::MutexGuard::unlocked(&mut acked, &mut halfway);
                    continue;
                }
                trace_wake("heartbeat-timeout", want);
                return None;
            }
        }
        trace_wake("heartbeat-complete", want);
        Some(started.elapsed())
    }

    fn ticks(&self) -> u64 {
        *self.acked.lock()
    }
}

/// Kept in the registered callback, so source destruction is observable even
/// while a connection still holds a sender and successfully writes its eventfd.
struct LoopBeat(Arc<Beat>);

impl LoopBeat {
    fn acknowledge(&self) {
        self.0.acknowledge();
    }
}

impl Drop for LoopBeat {
    fn drop(&mut self) {
        trace_wake("source-dropped", self.0.ticks());
    }
}

/// Keeps the liveness socket bound; unlinks it when dropped.
pub struct Server {
    _unlink: UnlinkOnDrop,
}

/// Bind the liveness socket for the control socket at `control` with `bind`
/// (which binds it private to this user, as the control socket is) and start
/// answering on it. `None`, with the reason on stderr, when it cannot be
/// bound: a harness without liveness still drives the desktop.
pub fn serve<D: 'static>(
    control: &Path,
    handle: &LoopHandle<'static, D>,
    bind: impl FnOnce(&Path) -> std::io::Result<std::os::unix::net::UnixListener>,
) -> Option<Server> {
    let path = socket_path(control);
    let (ping, source) = match calloop::ping::make_ping() {
        Ok(pair) => pair,
        Err(error) => {
            eprintln!("tilo compositor: liveness ping: {error}");
            return None;
        }
    };
    let beat = Arc::new(Beat {
        requested: AtomicU64::new(0),
        sent: AtomicU64::new(0),
        acked: Mutex::new(0),
        wake: Condvar::new(),
        arm_requested: std::sync::atomic::AtomicBool::new(false),
    });
    let on_loop = LoopBeat(Arc::clone(&beat));
    if let Err(error) = handle.insert_source(source, move |(), (), _| on_loop.acknowledge()) {
        eprintln!("tilo compositor: liveness source: {error}");
        return None;
    }
    let listener = match bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("tilo compositor: liveness bind {}: {error}", path.display());
            return None;
        }
    };
    let unlink = UnlinkOnDrop(path.clone());
    wake_trace::enable();
    trace_wake("source-registered", 0);
    install_capture_handler();
    let spawned = std::thread::Builder::new()
        .name("tilo-liveness".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let (beat, ping) = (Arc::clone(&beat), ping.clone());
                // A connection of its own, so a slow thread dump for one
                // client never delays another's heartbeat.
                let _ = std::thread::Builder::new()
                    .name("tilo-liveness-conn".into())
                    .spawn(move || answer(stream, &beat, &ping));
            }
        });
    if let Err(error) = spawned {
        eprintln!("tilo compositor: liveness thread: {error}");
        return None;
    }
    eprintln!("tilo compositor liveness listening on {}", path.display());
    Some(Server { _unlink: unlink })
}

/// Serve the thread listing alone on `<control>.live`, for a process that keeps no main loop of
/// its own: `threads` is answered exactly as a session answers it — the same report, from
/// [`dump_threads`] — and a heartbeat is answered alive at once, as a process with no loop has
/// none to stall. `bind` binds the socket private to this user, as the caller's control socket is.
pub fn serve_threads(
    control: &Path,
    bind: impl FnOnce(&Path) -> std::io::Result<std::os::unix::net::UnixListener>,
) -> Option<Server> {
    let path = socket_path(control);
    let listener = match bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("tilo liveness: bind {}: {error}", path.display());
            return None;
        }
    };
    let unlink = UnlinkOnDrop(path);
    install_capture_handler();
    let spawned = std::thread::Builder::new()
        .name("tilo-liveness".into())
        .spawn(move || {
            for stream in listener.incoming().flatten() {
                let _ = std::thread::Builder::new()
                    .name("tilo-liveness-conn".into())
                    .spawn(move || answer_threads(stream));
            }
        });
    if let Err(error) = spawned {
        eprintln!("tilo liveness: thread: {error}");
        return None;
    }
    Some(Server { _unlink: unlink })
}

/// The answers a process with no main loop gives: its threads, and a heartbeat that is its own.
fn answer_threads(stream: UnixStream) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    loop {
        let line = match wire_frame::read_line_or_eof(&mut reader, MAX_REQUEST_LINE_BYTES) {
            Ok(Some(bytes)) => match String::from_utf8(bytes) {
                Ok(line) => line,
                Err(_) => return,
            },
            Ok(None) | Err(_) => return,
        };
        let answer = match serde_json::from_str::<Request>(&line) {
            Ok(Request::Threads) => Answer::Threads(dump_threads()),
            Ok(Request::Heartbeat { .. }) => Answer::Alive {
                ticks: 0,
                latency_ms: 0.0,
                halfway: None,
            },
            Ok(_) => Answer::Err("no main loop is here to ask that of".into()),
            Err(error) => Answer::Err(format!("bad liveness request: {error}")),
        };
        if !write_answer(&mut writer, &answer) {
            return;
        }
    }
}

fn write_answer(writer: &mut UnixStream, answer: &Answer) -> bool {
    let Ok(mut encoded) = serde_json::to_vec(answer) else {
        return false;
    };
    encoded.push(b'\n');
    writer.write_all(&encoded).is_ok()
}

fn answer(stream: UnixStream, beat: &Beat, ping: &calloop::ping::Ping) {
    let Ok(mut writer) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(stream);
    loop {
        let line = match wire_frame::read_line_or_eof(&mut reader, MAX_REQUEST_LINE_BYTES) {
            Ok(Some(bytes)) => {
                let Ok(line) = String::from_utf8(bytes) else {
                    return;
                };
                line
            }
            Err(wire_frame::FrameError::TooLarge(_)) => {
                let _ = write_answer(
                    &mut writer,
                    &Answer::Err(format!(
                        "liveness request exceeds {MAX_REQUEST_LINE_BYTES} bytes"
                    )),
                );
                return;
            }
            Ok(None) | Err(_) => return,
        };
        let answer = match serde_json::from_str::<Request>(&line) {
            Ok(Request::Heartbeat { budget_ms }) => {
                let budget = budget_ms
                    .map_or(DEFAULT_BUDGET, Duration::from_millis)
                    .min(MAX_BUDGET);
                heartbeat_answer(beat, ping, budget)
            }
            Ok(Request::Threads) => Answer::Threads(dump_threads()),
            Ok(Request::ForbidMainThreadFiles) => {
                beat.arm_requested.store(true, Ordering::SeqCst);
                // The loop arms the audit before it acknowledges this beat.
                match beat.heartbeat(ping, MAX_BUDGET, || {}) {
                    Some(_) => match main_thread_files::report() {
                        Ok(_) => Answer::Armed,
                        Err(error) => Answer::Err(error),
                    },
                    None => Answer::Err(
                        "the main loop did not arm the file audit within the budget".into(),
                    ),
                }
            }
            Ok(Request::MainThreadFiles) => match main_thread_files::report() {
                Ok(walks) => Answer::MainThreadFiles(walks),
                Err(error) => Answer::Err(error),
            },
            Err(error) => Answer::Err(format!("bad liveness request: {error}")),
        };
        if !write_answer(&mut writer, &answer) {
            return;
        }
    }
}

/// Ask the loop to acknowledge within `budget`, and answer how it went.
fn heartbeat_answer(beat: &Beat, ping: &calloop::ping::Ping, budget: Duration) -> Answer {
    let cpu_before = main_thread_cpu_ms();
    let starved_before = main_thread_starved_ms();
    let faults_before = main_thread_major_faults();
    let mut halfway = None;
    let sample_halfway = || {
        // A loop that computed through half the budget is slow, not
        // blocked, and may be inside the allocator: leave it alone.
        let computed = main_thread_cpu_ms().saturating_sub(cpu_before);
        let quarter_of_half = u64::try_from(budget.as_millis() / 8).unwrap_or(u64::MAX);
        if computed < quarter_of_half {
            halfway = Some(sample_main_thread());
        }
    };
    if let Some(latency) = beat.heartbeat(ping, budget, sample_halfway) {
        let answer = Answer::Alive {
            ticks: beat.ticks(),
            latency_ms: latency.as_secs_f64() * 1000.0,
            halfway,
        };
        if let Answer::Alive {
            halfway: Some(_), ..
        } = &answer
        {
            eprintln!(
                "tilo compositor: main loop came back late\n{}",
                render(&answer)
            );
        }
        return answer;
    }
    // Before the dump: it takes time of its own.
    let main_thread_cpu_ms = main_thread_cpu_ms().saturating_sub(cpu_before);
    let main_thread_starved_ms = main_thread_starved_ms().saturating_sub(starved_before);
    let main_thread_queued =
        main_thread_state() == "R" && halfway.as_ref().is_none_or(|thread| thread.state == "R");
    // Snapshot before dumping: capture signals themselves can wake epoll and
    // must not overwrite the sequence that led to the failed heartbeat.
    let wake_trace = wake_trace::render();
    let mut answer = Answer::Stalled {
        budget_ms: u64::try_from(budget.as_millis()).unwrap_or(u64::MAX),
        ticks: beat.ticks(),
        main_thread_cpu_ms,
        main_thread_starved_ms,
        main_thread_queued,
        main_thread_major_faults: main_thread_major_faults().saturating_sub(faults_before),
        threads: Vec::new(),
        halfway,
    };
    // A loop still working is slow and will be asked again; interrupting it
    // could stop it inside the allocator for good (see the module docs).
    let threads = if answer.stalled_but_working() {
        list_threads()
    } else {
        dump_threads()
    };
    if let Answer::Stalled {
        threads: listed,
        main_thread_major_faults: faults,
        ..
    } = &mut answer
    {
        *listed = threads;
        // A fault in progress at the deadline is counted once it is served,
        // which the report gave it time for.
        *faults = main_thread_major_faults().saturating_sub(faults_before);
    }
    eprintln!(
        "tilo compositor: main loop stalled\n{}\n{}",
        render(&answer),
        wake_trace
    );
    answer
}

/// A stall or thread listing as the text a person reads.
#[must_use]
pub fn render(answer: &Answer) -> String {
    let (head, threads) = match answer {
        Answer::Stalled {
            budget_ms,
            ticks,
            main_thread_cpu_ms,
            main_thread_starved_ms,
            main_thread_queued,
            main_thread_major_faults,
            threads,
            halfway: _,
        } => (
            format!(
                "main loop did not acknowledge a wake within {budget_ms} ms (acknowledged {ticks} \
                 before); the main thread used {main_thread_cpu_ms} ms of CPU, waited \
                 {main_thread_starved_ms} ms for a core{} and took {main_thread_major_faults} \
                 major page fault(s) meanwhile: {}",
                if *main_thread_queued {
                    " (and was still queued for one)"
                } else {
                    ""
                },
                match answer.stall_kind() {
                    Some(StallKind::Busy) => "it is busy",
                    Some(StallKind::Starved) => "it is starved of CPU",
                    Some(StallKind::Paging) =>
                        "it is paging: code or a mapped file is read back from disk, not a file \
                         the loop opened",
                    _ => "it is blocked",
                }
            ),
            threads,
        ),
        Answer::Threads(threads) => ("threads".to_string(), threads),
        Answer::Alive {
            ticks,
            latency_ms,
            halfway,
        } => {
            let mut out =
                format!("main loop alive: {ticks} ticks, last wake took {latency_ms:.1} ms");
            if let Some(thread) = halfway {
                let _ = write!(
                    out,
                    "; halfway through the budget the main thread {} \"{}\" was in state {} \
                     waiting in {}\n{}",
                    thread.tid, thread.name, thread.state, thread.wait, thread.backtrace
                );
            }
            return out;
        }
        Answer::Err(message) => return message.clone(),
        Answer::Armed => return "main-thread file audit armed".to_string(),
        Answer::MainThreadFiles(walks) => {
            let mut out = format!("the main thread walked {} path(s)", walks.len());
            for walk in walks {
                let _ = write!(
                    out,
                    "\n\n{} {} ({}x)\n{}",
                    walk.syscall, walk.path, walk.count, walk.backtrace
                );
            }
            return out;
        }
    };
    let mut out = head;
    if let Answer::Stalled {
        halfway: Some(thread),
        ..
    } = answer
    {
        let _ = write!(
            out,
            "\n\nhalfway through the budget, the main thread {} \"{}\" was in state {} \
             waiting in {}\n{}",
            thread.tid, thread.name, thread.state, thread.wait, thread.backtrace
        );
    }
    for thread in threads {
        let _ = write!(
            out,
            "\n\nthread {} \"{}\" state {} waiting in {}\n{}",
            thread.tid, thread.name, thread.state, thread.wait, thread.backtrace
        );
    }
    out
}

/// The real-time signal whose handler captures a thread's backtrace.
fn capture_signal() -> libc::c_int {
    libc::SIGRTMIN().saturating_add(4)
}

/// One dump at a time: a thread answers the dump that asks it now.
static ONE_DUMP_AT_A_TIME: Mutex<()> = Mutex::new(());

pub fn gettid() -> i32 {
    // SAFETY: `gettid` takes no arguments and cannot fail.
    i32::try_from(unsafe { libc::syscall(libc::SYS_gettid) }).unwrap_or(-1)
}

pub fn install_capture_handler() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        capture::warm_up();
        // SAFETY: a zeroed `sigaction` is valid; the handler is an
        // `extern "C" fn(c_int)` and stays valid for the process's life.
        let status = unsafe {
            let mut action: libc::sigaction = std::mem::zeroed();
            action.sa_sigaction = capture::answer as extern "C" fn(libc::c_int) as usize;
            action.sa_flags = libc::SA_RESTART;
            libc::sigemptyset(&raw mut action.sa_mask);
            libc::sigaction(capture_signal(), &raw const action, std::ptr::null_mut())
        };
        if status != 0 {
            eprintln!(
                "tilo compositor: liveness backtrace handler: {}",
                std::io::Error::last_os_error()
            );
        }
    });
}

/// Time the main thread has spent runnable and waiting for a core, in
/// milliseconds, per `/proc/<pid>/task/<tid>/schedstat` (`run_ns wait_ns
/// timeslices`). Zero when the kernel has no scheduler statistics.
fn main_thread_starved_ms() -> u64 {
    // SAFETY: `getpid` takes no arguments and cannot fail.
    let pid = unsafe { libc::getpid() };
    std::fs::read_to_string(format!("/proc/self/task/{pid}/schedstat"))
        .ok()
        .and_then(|stat| stat.split_whitespace().nth(1)?.parse::<u64>().ok())
        .map_or(0, |wait_ns| wait_ns / 1_000_000)
}

/// The main thread's scheduler state letter, `?` when unreadable.
fn main_thread_state() -> String {
    main_thread_stat_fields()
        .first()
        .cloned()
        .unwrap_or_else(|| "?".into())
}

/// Major page faults the main thread has taken (`majflt` in its `stat`).
fn main_thread_major_faults() -> u64 {
    main_thread_stat_fields()
        .get(9)
        .and_then(|field| field.parse().ok())
        .unwrap_or(0)
}

/// The main thread's `stat` fields after its parenthesised name: the state is
/// field 0.
fn main_thread_stat_fields() -> Vec<String> {
    // SAFETY: `getpid` takes no arguments and cannot fail.
    let pid = unsafe { libc::getpid() };
    std::fs::read_to_string(format!("/proc/self/task/{pid}/stat"))
        .unwrap_or_default()
        .rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace().map(str::to_string).collect())
        .unwrap_or_default()
}

/// CPU time the main thread (the thread whose id is the process id) has used,
/// in milliseconds, at the kernel's clock-tick resolution.
fn main_thread_cpu_ms() -> u64 {
    // SAFETY: `getpid` takes no arguments and cannot fail.
    let pid = unsafe { libc::getpid() };
    let stat = std::fs::read_to_string(format!("/proc/self/task/{pid}/stat")).unwrap_or_default();
    // After the parenthesised name: state is field 0, utime 11, stime 12.
    let ticks: u64 = stat
        .rsplit_once(')')
        .map(|(_, rest)| rest.split_whitespace().skip(11).take(2))
        .into_iter()
        .flatten()
        .filter_map(|field| field.parse::<u64>().ok())
        .sum();
    // SAFETY: `sysconf` with a valid name has no preconditions.
    let hz = u64::try_from(unsafe { libc::sysconf(libc::_SC_CLK_TCK) }).unwrap_or(100);
    ticks
        .saturating_mul(1000)
        .checked_div(hz.max(1))
        .unwrap_or(0)
}

/// Why a thread may not be interrupted to capture its stack, or `None` when it
/// may: it is on a core, or blocked inside a system call (`/proc/<tid>/syscall`
/// gives its number) other than the memory calls the allocator makes while it
/// holds its lock. The handler allocates nothing, so a thread busy on a core is
/// captured wherever it is: a stall that burns CPU names its stack too. One
/// blocked outside a system call (a page fault) or inside such a memory call is
/// left alone, as the kernel may hold it there for as long as the fault takes.
fn not_interruptible(syscall: &str) -> Option<String> {
    /// The system calls glibc's allocator makes with an arena locked.
    const ALLOCATOR_SYSCALLS: [libc::c_long; 6] = [
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_brk,
    ];
    let first = syscall.split_whitespace().next().unwrap_or("");
    match first.parse::<libc::c_long>() {
        Ok(number) if number >= 0 && !ALLOCATOR_SYSCALLS.contains(&number) => None,
        Ok(number) if number >= 0 => Some(format!(
            "it was in memory system call {number}, which the allocator makes with its lock held"
        )),
        Ok(_) => Some("it was blocked outside a system call (a page fault)".into()),
        Err(_) if first == "running" => None,
        Err(_) => Some(format!("its system call state is unreadable ({first:?})")),
    }
}

/// Why thread `tid` of this process may not be interrupted, or `None` when it
/// may: [`not_interruptible`] from its system call, or
/// [`not_interruptible_waiting_in`] from its wait channel when the system call
/// cannot be read. A process that holds key material makes itself
/// undumpable, which hands its `/proc` entries to root: `syscall` (0400) can
/// no longer be read, `wchan` (0444) still can.
fn why_not_interruptible(tid: i32) -> Option<String> {
    match std::fs::read_to_string(format!("/proc/self/task/{tid}/syscall")) {
        Ok(syscall) => not_interruptible(&syscall),
        Err(_) => not_interruptible_waiting_in(
            std::fs::read_to_string(format!("/proc/self/task/{tid}/wchan"))
                .unwrap_or_default()
                .trim(),
        ),
    }
}

/// [`not_interruptible`] for a thread whose system call cannot be read,
/// from the kernel function it sleeps in (`/proc/<tid>/wchan`): only the
/// waits a blocked thread makes on a lock, a condvar, its event loop, a timer,
/// a pipe or a socket, none of which the allocator makes with its lock held.
/// Kernels rename these functions: newer ones sleep a futex waiter in
/// `__futex_wait` and a pipe reader in `anon_pipe_read`, so both spellings
/// are listed.
fn not_interruptible_waiting_in(wchan: &str) -> Option<String> {
    const BLOCKING_WAITS: [&str; 15] = [
        "do_epoll_wait",
        "ep_poll",
        "do_sys_poll",
        "do_poll",
        "do_select",
        "core_sys_select",
        "do_nanosleep",
        "hrtimer_nanosleep",
        "pipe_read",
        "anon_pipe_read",
        "pipe_wait_readable",
        "wait_woken",
        "unix_stream_data_wait",
        "unix_stream_read_generic",
        "skb_wait_for_more_packets",
    ];
    if wchan.trim_start_matches('_').starts_with("futex_") || BLOCKING_WAITS.contains(&wchan) {
        None
    } else if wchan.is_empty() || wchan == "0" {
        // On a core: captured, as a running thread whose system call reads is.
        None
    } else {
        Some(format!(
            "it was waiting in {wchan}, which may be inside the allocator, and its system \
             call state is unreadable"
        ))
    }
}

/// Every thread of this process by its scheduler state and what it waits in,
/// without interrupting any of them.
fn list_threads() -> Vec<ThreadReport> {
    let tids = thread_ids();
    tids.iter()
        .map(|&tid| {
            report(
                tid,
                "not captured: the main loop is still working, so no thread is interrupted".into(),
            )
        })
        .collect()
}

/// The ids of this process's threads, in order.
fn thread_ids() -> Vec<i32> {
    let mut tids: Vec<i32> = std::fs::read_dir("/proc/self/task")
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    tids.sort_unstable();
    tids
}

/// One thread's report: its name, state and wait channel from `/proc`, with
/// `backtrace`.
fn report(tid: i32, backtrace: String) -> ThreadReport {
    let task = |file: &str| {
        std::fs::read_to_string(format!("/proc/self/task/{tid}/{file}")).unwrap_or_default()
    };
    let state = task("stat")
        .rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next().map(str::to_string))
        .unwrap_or_else(|| "?".into());
    ThreadReport {
        tid,
        name: task("comm").trim().to_string(),
        state,
        wait: task("wchan").trim().to_string(),
        backtrace,
    }
}

/// Every thread of this process: its scheduler state, what it waits in and,
/// for each one blocked where interrupting it is safe ([`not_interruptible`]),
/// its backtrace.
pub fn dump_threads() -> Vec<ThreadReport> {
    let _one = ONE_DUMP_AT_A_TIME.lock();

    // SAFETY: `getpid` takes no arguments and cannot fail.
    let pid = unsafe { libc::getpid() };
    let me = gettid();
    let tids = thread_ids();
    let others: Vec<i32> = tids.iter().copied().filter(|&tid| tid != me).collect();
    let ask = capture::Ask::new(&others);
    let mut signalled = Vec::with_capacity(others.len());
    let mut exited = Vec::new();
    let mut left_alone: Vec<(i32, String)> = Vec::new();
    for &tid in &others {
        if let Some(why) = why_not_interruptible(tid) {
            left_alone.push((tid, why));
            continue;
        }
        if signal_capture(&ask, tid) {
            signalled.push(tid);
        } else {
            exited.push(tid);
        }
    }
    let own = own_ips();
    let deadline = Instant::now()
        .checked_add(DUMP_WAIT)
        .unwrap_or_else(Instant::now);
    wait_for_captures(&ask, pid, &mut signalled, &mut left_alone, deadline);

    // Every captured stack, named in one pass over the symbol table.
    let stacks: Vec<(i32, Vec<usize>)> = tids
        .iter()
        .filter_map(|&tid| {
            if tid == me {
                Some((tid, own.clone()))
            } else if left_alone.iter().any(|(alone, _)| *alone == tid) || exited.contains(&tid) {
                None
            } else {
                ask.ips(tid).map(|ips| (tid, ips))
            }
        })
        .collect();
    let named = symtab::render_all(
        &stacks
            .iter()
            .map(|(_, ips)| ips.as_slice())
            .collect::<Vec<_>>(),
    );
    let mut named: HashMap<i32, String> = stacks.iter().map(|(tid, _)| *tid).zip(named).collect();

    tids.iter()
        .map(|&tid| {
            let backtrace =
                if let Some((_, why)) = left_alone.iter().find(|(alone, _)| *alone == tid) {
                    format!("not interrupted: {why}")
                } else if exited.contains(&tid) {
                    "no backtrace: the thread had exited".into()
                } else if let Some(frames) = named.remove(&tid) {
                    frames
                } else {
                    unanswered()
                };
            report(tid, backtrace)
        })
        .collect()
}

/// The calling thread's return addresses, innermost first.
fn own_ips() -> Vec<usize> {
    let mut ips = Vec::new();
    backtrace::trace(|frame| {
        ips.push(frame.ip().addr());
        true
    });
    ips
}

/// Send `tid` the capture signal for `ask`; `false` when it could not be
/// sent (the thread has exited) or `ask` has no slot for it.
fn signal_capture(ask: &capture::Ask, tid: i32) -> bool {
    if !ask.has_room_for(tid) {
        return false;
    }
    // SAFETY: `tgkill` on a thread id of this process; the thread may have
    // exited since the listing, which fails harmlessly. The handler is
    // installed before any dump.
    unsafe { libc::syscall(libc::SYS_tgkill, libc::getpid(), tid, capture_signal()) == 0 }
}

/// What a signalled thread that never answered is reported as.
fn unanswered() -> String {
    format!(
        "no backtrace: the thread did not answer the capture signal within {} ms, so it was \
         inside the allocator or loader",
        DUMP_WAIT.as_millis()
    )
}

/// The backtrace of thread `tid` of this process, blocked in a system call
/// the caller knows is safe to interrupt (one a seccomp listener holds), or
/// `None` when it does not answer within [`DUMP_WAIT`].
fn capture_thread(tid: i32) -> Option<String> {
    let _one = ONE_DUMP_AT_A_TIME.lock();
    let ask = capture::Ask::new(&[tid]);
    if !signal_capture(&ask, tid) {
        return None;
    }
    let deadline = Instant::now()
        .checked_add(DUMP_WAIT)
        .unwrap_or_else(Instant::now);
    ask.wait(&[tid], deadline);
    ask.frames(tid)
}

/// The return addresses of thread `tid` of this process, innermost first,
/// while a seccomp listener holds its system call, or why there is none.
/// Bounded by [`HELD_CAPTURE_WAIT`] in all: the caller holds the call, and a
/// thread dump that started meanwhile (the liveness stall report, which
/// leaves a thread in a seccomp wait alone) would otherwise keep it held for
/// that dump's whole wait and then this capture's.
///
/// Addresses, not names: naming them reads the executable's whole symbol
/// table, tens of milliseconds in a large debug build, and every one of them
/// is time the held call spends on the main thread. The reader names them
/// ([`symtab::render_all`]).
pub(crate) fn capture_held_thread(tid: i32) -> Result<Vec<usize>, String> {
    let deadline = Instant::now()
        .checked_add(HELD_CAPTURE_WAIT)
        .unwrap_or_else(Instant::now);
    let Some(_one) = ONE_DUMP_AT_A_TIME.try_lock_until(deadline) else {
        return Err(format!(
            "no backtrace: a thread dump was in progress for {} ms",
            HELD_CAPTURE_WAIT.as_millis()
        ));
    };
    let ask = capture::Ask::new(&[tid]);
    if !signal_capture(&ask, tid) {
        return Err("no backtrace: the main thread could not be signalled".into());
    }
    ask.wait_yielding(&[tid], deadline);
    ask.ips(tid).ok_or_else(|| {
        format!(
            "no backtrace: the main thread did not answer the capture signal within {} ms",
            HELD_CAPTURE_WAIT.as_millis()
        )
    })
}

/// The main thread's state and, where it may be interrupted
/// ([`not_interruptible`]), its backtrace, under the system call it is in.
fn sample_main_thread() -> ThreadReport {
    // SAFETY: `getpid` takes no arguments and cannot fail.
    let main = unsafe { libc::getpid() };
    let frames = match why_not_interruptible(main) {
        Some(why) => format!("not interrupted: {why}"),
        None => capture_thread(main).unwrap_or_else(|| {
            "no backtrace: the main thread did not answer the capture signal".into()
        }),
    };
    let syscall = std::fs::read_to_string(format!("/proc/self/task/{main}/syscall"))
        .map_or_else(|_| "unreadable".to_string(), |line| line.trim().to_string());
    report(main, format!("system call: {syscall}\n{frames}"))
}

/// Wait until every thread in `signalled` has answered `ask` or `deadline`
/// passes. A main thread initially left alone (in a page fault, or a memory
/// call of the allocator) is revisited meanwhile: it can already be asleep by the time the others'
/// stacks arrive, under the same allocator exclusions and deadline.
fn wait_for_captures(
    ask: &capture::Ask,
    main: i32,
    signalled: &mut Vec<i32>,
    left_alone: &mut Vec<(i32, String)>,
    deadline: Instant,
) {
    while Instant::now() < deadline {
        if let Some(index) = left_alone.iter().position(|(tid, _)| *tid == main) {
            if let Some(why) = why_not_interruptible(main) {
                if let Some((_, note)) = left_alone.get_mut(index) {
                    *note = format!("initial capture deferred; latest observation: {why}");
                }
            } else {
                left_alone.remove(index);
                if signal_capture(ask, main) {
                    signalled.push(main);
                }
            }
        }
        if signalled.iter().all(|&tid| ask.answered(tid))
            && !left_alone.iter().any(|(tid, _)| *tid == main)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufRead as _;

    use super::*;

    fn stalled(cpu: u64, starved: u64) -> Answer {
        Answer::Stalled {
            budget_ms: 500,
            ticks: 1,
            main_thread_cpu_ms: cpu,
            main_thread_starved_ms: starved,
            main_thread_queued: false,
            main_thread_major_faults: 0,
            threads: Vec::new(),
            halfway: None,
        }
    }

    fn main_thread_at_halfway(state: &str, wait: &str) -> ThreadReport {
        ThreadReport {
            tid: 1,
            name: "shell".into(),
            state: state.into(),
            wait: wait.into(),
            backtrace: String::new(),
        }
    }

    #[test]
    fn a_blocked_loop_is_sampled_halfway_through_the_budget() {
        install_capture_handler();
        // Nothing acknowledges: the loop is as blocked as it can be. The
        // process's main thread meanwhile waits for this test, in a system
        // call it may be interrupted in.
        let beat = Beat {
            requested: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            acked: Mutex::new(0),
            wake: Condvar::new(),
            arm_requested: std::sync::atomic::AtomicBool::new(false),
        };
        let (ping, _source) = calloop::ping::make_ping().unwrap();
        let answer = heartbeat_answer(&beat, &ping, Duration::from_millis(200));
        let Answer::Stalled {
            halfway: Some(halfway),
            ..
        } = &answer
        else {
            panic!("a stall without its halfway sample: {answer:?}");
        };
        // SAFETY: `getpid` takes no arguments and cannot fail.
        assert_eq!(halfway.tid, unsafe { libc::getpid() });
        assert!(
            halfway.backtrace.starts_with("system call: ")
                && !halfway.backtrace.contains("not interrupted")
                && !halfway.backtrace.contains("no backtrace"),
            "the waiting main thread's stack: {halfway:#?}"
        );
        assert!(render(&answer).contains("halfway through the budget"));
    }

    tilo_test_env::scenario! {
        fn a_stalled_loop_is_told_working_starved_paging_or_blocked;

        phase a_loop_that_ran_or_waited_to_run_is_slow_and_one_that_did_neither_is_blocked;
        {
            assert!(stalled(400, 0).stalled_but_working(), "computing");
            assert!(stalled(0, 400).stalled_but_working(), "starved of a core");
            assert!(
                !stalled(0, 0).stalled_but_working(),
                "asleep and waiting for nothing: a deadlock or a missed wake"
            );
            assert!(
                !stalled(10, 20).stalled_but_working(),
                "a sliver of either does not make it working"
            );
            assert!(render(&stalled(0, 400)).contains("starved"));
            assert!(render(&stalled(0, 0)).contains("blocked"));
        }

        phase a_loop_queued_for_a_core_throughout_is_starved_though_the_kernel_has_not_counted_it;
        {
            let mut answer = stalled(0, 0);
            if let Answer::Stalled {
                main_thread_queued,
                halfway,
                ..
            } = &mut answer
            {
                *main_thread_queued = true;
                *halfway = Some(main_thread_at_halfway("R", "0"));
            }
            assert!(answer.stalled_but_working());
            assert!(render(&answer).contains("starved"));
        }

        phase a_loop_asleep_in_a_page_fault_is_paging_and_one_asleep_in_a_read_is_blocked;
        {
            let waiting_for_a_page = |faults| {
                let mut answer = stalled(0, 0);
                if let Answer::Stalled {
                    main_thread_major_faults,
                    halfway,
                    ..
                } = &mut answer
                {
                    *main_thread_major_faults = faults;
                    *halfway = Some(main_thread_at_halfway("D", "folio_wait_bit_common"));
                }
                answer
            };
            let paging = waiting_for_a_page(3);
            assert!(paging.stalled_but_working());
            assert!(render(&paging).contains("paging"));
            // The same wait without a major fault is the page cache serving a
            // `read` the loop made: a file read on the main thread.
            let reading = waiting_for_a_page(0);
            assert!(!reading.stalled_but_working());
            assert!(render(&reading).contains("blocked"));
            // Thrashing, the thread is as often runnable, between two faults.
            let mut thrashing = waiting_for_a_page(1083);
            if let Answer::Stalled { halfway, .. } = &mut thrashing {
                *halfway = Some(main_thread_at_halfway("R", "0"));
            }
            assert!(thrashing.stalled_but_working());
            assert!(render(&thrashing).contains("paging"));
            // Asleep with a fault behind it, it waits on something else.
            let mut asleep = waiting_for_a_page(1);
            if let Answer::Stalled { halfway, .. } = &mut asleep {
                *halfway = Some(main_thread_at_halfway("S", "futex_wait_queue"));
            }
            assert!(!asleep.stalled_but_working());
        }
    }

    #[test]
    fn only_a_thread_blocked_in_a_system_call_outside_the_allocator_is_interrupted() {
        // `/proc/<tid>/syscall`: the number and arguments of the call a
        // thread is blocked in, `-1` when blocked outside one, or `running`.
        let futex = format!(
            "{} 0x7f00 0x80 0x0 0x0 0x0 0x0 0x7ffd 0x7f12",
            libc::SYS_futex
        );
        assert_eq!(
            not_interruptible(&futex),
            None,
            "waiting on a lock or a condvar"
        );
        let poll = format!(
            "{} 0x5 0x2 0xffffffff 0x0 0x0 0x0 0x7ffd 0x7f12",
            libc::SYS_ppoll
        );
        assert_eq!(
            not_interruptible(&poll),
            None,
            "asleep in the event loop's poll"
        );
        for call in [
            libc::SYS_mmap,
            libc::SYS_munmap,
            libc::SYS_madvise,
            libc::SYS_brk,
        ] {
            let line = format!("{call} 0x0 0x21000 0x3 0x22 0xffffffff 0x0 0x7ffd 0x7f12");
            assert!(
                not_interruptible(&line).is_some(),
                "the allocator makes system call {call} with its arena locked"
            );
        }
        assert!(
            not_interruptible("-1 0x7ffd 0x7f12").is_some(),
            "a page fault"
        );
        assert_eq!(not_interruptible("running"), None, "on a core");
        assert!(not_interruptible("").is_some(), "unreadable");
        // An undumpable process cannot read its threads' system calls; the
        // wait channel stands in.
        for wait in [
            "futex_do_wait",
            "futex_wait_queue",
            "__futex_wait",
            "anon_pipe_read",
            "do_epoll_wait",
            "do_nanosleep",
        ] {
            assert_eq!(not_interruptible_waiting_in(wait), None, "{wait}");
        }
        for wait in ["", "0"] {
            assert_eq!(
                not_interruptible_waiting_in(wait),
                None,
                "on a core: {wait:?}"
            );
        }
        for wait in ["rwsem_down_write_slowpath", "folio_wait_bit_common"] {
            assert!(not_interruptible_waiting_in(wait).is_some(), "{wait:?}");
        }
    }

    #[test]
    fn a_running_thread_is_captured_where_it_spins() {
        use std::sync::atomic::AtomicBool;
        install_capture_handler();
        let stop = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let (spinning, spun) = (Arc::clone(&stop), Arc::clone(&started));
        let worker = std::thread::Builder::new()
            .name("liveness-spin".into())
            .spawn(move || {
                // On a core and never in a system call: the state a busy
                // loop is in, allocator included, when the probe asks.
                spun.store(true, Ordering::Release);
                while !spinning.load(Ordering::Relaxed) {
                    std::hint::spin_loop();
                }
            })
            .unwrap();
        while !started.load(Ordering::Acquire) {
            std::thread::yield_now();
        }
        let threads = dump_threads();
        stop.store(true, Ordering::Relaxed);
        worker.join().unwrap();
        let listed = threads
            .iter()
            .find(|thread| thread.name == "liveness-spin")
            .expect("the spinning thread is listed");
        assert!(
            listed
                .backtrace
                .contains("a_running_thread_is_captured_where_it_spins"),
            "a thread busy on a core names where it spins: {listed:#?}"
        );
    }

    #[test]
    fn a_heartbeat_queued_after_acknowledgement_survives_the_next_dispatch() {
        let beat = Arc::new(Beat {
            requested: AtomicU64::new(0),
            sent: AtomicU64::new(0),
            acked: Mutex::new(0),
            wake: Condvar::new(),
            arm_requested: std::sync::atomic::AtomicBool::new(false),
        });
        let (ping, source) = calloop::ping::make_ping().unwrap();
        let (acked_tx, acked_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let on_loop = LoopBeat(Arc::clone(&beat));
        let event_loop = std::thread::spawn(move || {
            let mut event_loop = calloop::EventLoop::<bool>::try_new().unwrap();
            event_loop
                .handle()
                .insert_source(source, move |(), (), first| {
                    on_loop.acknowledge();
                    if *first {
                        *first = false;
                        acked_tx.send(()).unwrap();
                        tilo_test_env::recv("the test to release the first callback", &release_rx);
                    }
                })
                .unwrap();
            let mut first = true;
            event_loop
                .dispatch(tilo_test_env::hang_bound(), &mut first)
                .unwrap();
            event_loop
                .dispatch(tilo_test_env::hang_bound(), &mut first)
                .unwrap();
        });
        let request = |beat: Arc<Beat>, ping: calloop::ping::Ping| {
            std::thread::spawn(move || beat.heartbeat(&ping, DEFAULT_BUDGET, || {}))
        };
        let first = request(Arc::clone(&beat), ping.clone());
        tilo_test_env::recv("the first heartbeat's acknowledgement", &acked_rx);
        assert!(first.join().unwrap().is_some());
        // The source has drained request 1, but its callback has not returned.
        // Request 2 must remain readable for the next dispatch, not disappear
        // when request 1's callback/dispatch finishes.
        let second = request(Arc::clone(&beat), ping);
        tilo_test_env::wait_until("the second ping write to return", || {
            beat.sent.load(Ordering::SeqCst) >= 2
        });
        release_tx.send(()).unwrap();
        assert!(second.join().unwrap().is_some());
        event_loop.join().unwrap();
        assert_eq!(beat.ticks(), 2);
    }

    #[test]
    fn capture_revisits_a_thread_left_alone_once_it_waits() {
        install_capture_handler();
        let _one = ONE_DUMP_AT_A_TIME.lock();
        let (ready_tx, ready) = std::sync::mpsc::channel();
        let (release_tx, release) = std::sync::mpsc::channel::<()>();
        let worker = std::thread::spawn(move || {
            ready_tx.send(gettid()).unwrap();
            let _ = release.recv();
        });
        let tid = tilo_test_env::recv("the worker's thread id", &ready);
        tilo_test_env::wait_until("the worker to wait in a system call", || {
            why_not_interruptible(tid).is_none()
                && std::fs::read_to_string(format!("/proc/self/task/{tid}/syscall"))
                    .is_ok_and(|syscall| syscall.trim() != "running")
        });
        // Left alone at first, as one in a page fault is: revisited as the dump waits.
        let ask = capture::Ask::new(&[tid]);
        let mut left_alone = vec![(tid, "it was blocked outside a system call".into())];
        let mut signalled = Vec::new();
        wait_for_captures(
            &ask,
            tid,
            &mut signalled,
            &mut left_alone,
            tilo_test_env::hang_deadline(),
        );
        let frames = ask.frames(tid);
        drop(release_tx);
        worker.join().unwrap();
        assert!(left_alone.is_empty(), "never revisited: {left_alone:?}");
        assert!(
            frames.is_some_and(|frames| frames.contains("recv")),
            "missing parked stack"
        );
    }

    #[test]
    fn the_liveness_socket_sits_beside_the_control_socket() {
        assert_eq!(
            socket_path(Path::new("/run/user/1000/tilo-session/test-control.sock")),
            PathBuf::from("/run/user/1000/tilo-session/test-control.sock.live")
        );
    }

    #[test]
    fn a_dump_names_the_calling_thread_and_its_frames() {
        install_capture_handler();
        let threads = dump_threads();
        let me = std::thread::current();
        assert!(
            threads
                .iter()
                .any(|thread| thread.backtrace.contains("dump_threads")),
            "no thread's backtrace shows the dump: {threads:#?} (running {me:?})"
        );
    }

    #[test]
    fn a_dumped_stack_reads_whole_on_one_line() {
        install_capture_handler();
        let threads = dump_threads();
        let mine = threads
            .iter()
            .find(|thread| thread.backtrace.contains("dump_threads"))
            .unwrap_or_else(|| panic!("no thread's backtrace shows the dump: {threads:#?}"));
        let line = mine.backtrace_on_one_line();
        assert!(!line.contains('\n'), "{line}");
        assert!(
            line.contains("dump_threads")
                && line.contains("a_dumped_stack_reads_whole_on_one_line"),
            "the line lost the frames under the innermost: {line}"
        );
        assert_eq!(
            line.split(" | ").count(),
            mine.backtrace
                .lines()
                .filter(|frame| !frame.trim().is_empty())
                .count(),
            "{line}"
        );
    }

    /// Threads parked in a `recv` until released, each named `name-N`.
    fn parked_threads(
        name: &str,
        count: usize,
        before_parking: impl Fn() + Send + Sync + Clone + 'static,
    ) -> (
        Vec<i32>,
        Vec<std::sync::mpsc::Sender<()>>,
        Vec<std::thread::JoinHandle<()>>,
    ) {
        let (ready_tx, ready) = std::sync::mpsc::channel::<i32>();
        let mut releases = Vec::new();
        let mut workers = Vec::new();
        for index in 0..count {
            let (release_tx, release) = std::sync::mpsc::channel::<()>();
            let ready_tx = ready_tx.clone();
            let before_parking = before_parking.clone();
            workers.push(
                std::thread::Builder::new()
                    .name(format!("{name}-{index}"))
                    .spawn(move || {
                        before_parking();
                        ready_tx.send(gettid()).unwrap();
                        let _ = release.recv();
                    })
                    .unwrap(),
            );
            releases.push(release_tx);
        }
        let tids: Vec<i32> = (0..count)
            .map(|_| tilo_test_env::recv("a parked thread's id", &ready))
            .collect();
        for &tid in &tids {
            tilo_test_env::wait_until("the thread to block in its recv", || {
                why_not_interruptible(tid).is_none()
            });
        }
        (tids, releases, workers)
    }

    /// Every answer is kept while another thread's answer is still being
    /// written: one thread stops mid-write, the others answer only once it
    /// has, and it goes on after they have had time to.
    #[test]
    fn answers_arriving_while_another_is_being_written_are_all_kept() {
        install_capture_handler();
        let (tids, releases, workers) = parked_threads("liveness-many", 16, || {});
        let held = capture::HeldWriter::hold(*tids.first().expect("parked threads"));
        let release_later = std::thread::spawn(move || {
            held.wait_until_writing();
            // The window the other answers arrive in; what is kept does not
            // depend on its length.
            std::thread::sleep(Duration::from_millis(300));
            held.release();
        });
        let threads = dump_threads();
        release_later.join().unwrap();
        drop(releases);
        for worker in workers {
            worker.join().unwrap();
        }
        for tid in tids {
            let thread = threads
                .iter()
                .find(|thread| thread.tid == tid)
                .expect("every parked thread is listed");
            assert!(
                thread.backtrace.contains("recv"),
                "thread {tid} answered with where it waits:\n{}",
                thread.backtrace
            );
        }
    }

    #[test]
    fn a_thread_that_does_not_answer_is_told_apart_from_one_that_did() {
        install_capture_handler();
        let block_capture = || {
            // SAFETY: a zeroed set with one signal added, masked on this
            // thread alone.
            unsafe {
                let mut set: libc::sigset_t = std::mem::zeroed();
                libc::sigemptyset(&raw mut set);
                libc::sigaddset(&raw mut set, capture_signal());
                libc::pthread_sigmask(libc::SIG_BLOCK, &raw const set, std::ptr::null_mut());
            }
        };
        let (deaf, deaf_releases, deaf_workers) = parked_threads("liveness-deaf", 1, block_capture);
        let (heard, releases, workers) = parked_threads("liveness-heard", 8, || {});
        let threads = dump_threads();
        drop((deaf_releases, releases));
        for worker in deaf_workers.into_iter().chain(workers) {
            worker.join().unwrap();
        }
        let report = |tid: i32| {
            threads
                .iter()
                .find(|thread| thread.tid == tid)
                .map(|thread| thread.backtrace.clone())
                .expect("listed")
        };
        for tid in deaf {
            assert_eq!(report(tid), unanswered(), "the masked thread never answers");
        }
        for tid in heard {
            assert!(report(tid).contains("recv"), "{}", report(tid));
        }
    }

    #[test]
    fn another_threads_stack_is_captured_through_the_signal() {
        install_capture_handler();
        let (parked, release) = std::sync::mpsc::channel::<()>();
        let (ready_tx, ready) = std::sync::mpsc::channel::<i32>();
        let worker = std::thread::Builder::new()
            .name("liveness-probe".into())
            .spawn(move || {
                ready_tx.send(gettid()).unwrap();
                let _ = release.recv();
            })
            .unwrap();
        let tid = ready.recv().unwrap();
        // Only a thread blocked in a system call is interrupted: wait until
        // the worker is asleep in its `recv`, not still on its way there.
        tilo_test_env::wait_until("the worker to block in its recv", || {
            why_not_interruptible(tid).is_none()
        });
        let threads = dump_threads();
        drop(parked);
        worker.join().unwrap();
        let probe = threads
            .iter()
            .find(|thread| thread.name == "liveness-probe")
            .expect("the parked thread is listed");
        assert!(
            probe.backtrace.contains("recv"),
            "the parked thread's stack should show where it waits:\n{}",
            probe.backtrace
        );
    }

    /// A real `Beat` and a background `calloop::EventLoop` acknowledging its
    /// pings, so tests can drive the real `answer` over `UnixStream::pair()`.
    struct AnsweringLoop {
        beat: Arc<Beat>,
        ping: calloop::ping::Ping,
        stop: Arc<std::sync::atomic::AtomicBool>,
        handle: Option<std::thread::JoinHandle<()>>,
    }

    impl AnsweringLoop {
        fn start() -> Self {
            install_capture_handler();
            let beat = Arc::new(Beat {
                requested: AtomicU64::new(0),
                sent: AtomicU64::new(0),
                acked: Mutex::new(0),
                wake: Condvar::new(),
                arm_requested: std::sync::atomic::AtomicBool::new(false),
            });
            let (ping, source) = calloop::ping::make_ping().unwrap();
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let on_loop = LoopBeat(Arc::clone(&beat));
            let stopping = Arc::clone(&stop);
            let handle = std::thread::spawn(move || {
                let mut event_loop = calloop::EventLoop::<()>::try_new().unwrap();
                event_loop
                    .handle()
                    .insert_source(source, move |(), (), ()| on_loop.acknowledge())
                    .unwrap();
                while !stopping.load(Ordering::Acquire) {
                    event_loop
                        .dispatch(Some(Duration::from_millis(20)), &mut ())
                        .unwrap();
                }
            });
            Self {
                beat,
                ping,
                stop,
                handle: Some(handle),
            }
        }

        fn serve(&self) -> (UnixStream, std::thread::JoinHandle<()>) {
            let (client, server) = UnixStream::pair().unwrap();
            let beat = Arc::clone(&self.beat);
            let ping = self.ping.clone();
            let worker = std::thread::spawn(move || answer(server, &beat, &ping));
            (client, worker)
        }
    }

    impl Drop for AnsweringLoop {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            self.ping.ping();
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn read_reply(reader: &mut BufReader<UnixStream>) -> Option<String> {
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return None,
            // When the server closes without draining unread oversized input,
            // Linux reports ECONNRESET after the error reply has been read.
            Err(error)
                if line.is_empty() && error.kind() == std::io::ErrorKind::ConnectionReset =>
            {
                return None;
            }
            Ok(_) => {}
            Err(error) => panic!("unexpected liveness read error: {error}"),
        }
        assert!(line.ends_with('\n'), "every reply ends with a newline");
        line.pop();
        Some(line)
    }

    #[test]
    fn answer_handles_requests_exact_bound_malformed_eof_and_invalid_utf8() {
        const BOUND: usize = MAX_REQUEST_LINE_BYTES;
        let server = AnsweringLoop::start();

        // All four requests, a malformed line that keeps the connection alive,
        // and a final line without a trailing newline at EOF.
        let (mut client, worker) = server.serve();
        let mut reader = BufReader::new(client.try_clone().unwrap());

        client
            .write_all(b"{\"op\":\"heartbeat\",\"budget_ms\":500}\n")
            .unwrap();
        let raw = read_reply(&mut reader).expect("heartbeat answer");
        assert!(
            raw.starts_with(r#"{"alive":{"ticks":1,"latency_ms":"#)
                && raw.ends_with(r#","halfway":null}}"#),
            "heartbeat wire format changed: {raw}"
        );
        assert!(matches!(
            serde_json::from_str::<Answer>(&raw).unwrap(),
            Answer::Alive {
                ticks: 1,
                halfway: None,
                ..
            }
        ));

        client.write_all(b"{\"op\":\"threads\"}\n").unwrap();
        let raw = read_reply(&mut reader).expect("threads answer");
        match serde_json::from_str::<Answer>(&raw).unwrap() {
            Answer::Threads(threads) => assert!(!threads.is_empty()),
            other => panic!("expected threads answer, got {other:?}"),
        }

        client
            .write_all(b"{\"op\":\"main_thread_files\"}\n")
            .unwrap();
        let raw = read_reply(&mut reader).expect("main_thread_files answer");
        assert_eq!(
            raw,
            r#"{"err":"the main-thread file audit was never armed"}"#
        );

        client
            .write_all(b"{\"op\":\"forbid_main_thread_files\"}\n")
            .unwrap();
        let raw = read_reply(&mut reader).expect("forbid_main_thread_files answer");
        assert_eq!(
            raw,
            r#"{"err":"the main-thread file audit is armed on the main thread"}"#
        );

        client.write_all(b"not json\n").unwrap();
        let raw = read_reply(&mut reader).expect("malformed line answer");
        assert_eq!(
            raw,
            r#"{"err":"bad liveness request: expected ident at line 1 column 2"}"#
        );

        // Exact 4096-byte line of spaces around a valid request.
        let req = r#"{"op":"heartbeat","budget_ms":500}"#;
        let pad = BOUND.checked_sub(req.len()).unwrap();
        let left = pad / 2;
        let right = pad.saturating_sub(left);
        let padded = format!("{}{req}{}\n", " ".repeat(left), " ".repeat(right));
        assert_eq!(padded.len(), BOUND.saturating_add(1));
        client.write_all(padded.as_bytes()).unwrap();
        let raw = read_reply(&mut reader).expect("exact-bound request answer");
        assert!(
            matches!(
                serde_json::from_str::<Answer>(&raw).unwrap(),
                Answer::Alive { .. }
            ),
            "exact-bound line must succeed: {raw}"
        );

        // Final line without a trailing newline, followed by EOF.
        client
            .write_all(b"{\"op\":\"heartbeat\",\"budget_ms\":500}")
            .unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let raw = read_reply(&mut reader).expect("unterminated final line answer");
        assert!(
            matches!(
                serde_json::from_str::<Answer>(&raw).unwrap(),
                Answer::Alive { .. }
            ),
            "unterminated final line must succeed: {raw}"
        );
        assert_eq!(read_reply(&mut reader), None);
        worker.join().unwrap();

        // Invalid UTF-8 ends the connection without an answer.
        let (mut client, worker) = server.serve();
        let mut reader = BufReader::new(client.try_clone().unwrap());
        client
            .write_all(b"\xff\xfe\n{\"op\":\"heartbeat\"}\n")
            .unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        assert_eq!(read_reply(&mut reader), None);
        worker.join().unwrap();
    }

    #[test]
    fn answer_refuses_an_overlong_line_and_does_not_buffer_unterminated_megabyte() {
        use std::os::fd::AsRawFd as _;
        const BOUND: usize = MAX_REQUEST_LINE_BYTES;
        let server = AnsweringLoop::start();

        // One byte over the bound: one error naming the bound, then EOF
        // without answering the following valid request.
        let (mut client, worker) = server.serve();
        let mut reader = BufReader::new(client.try_clone().unwrap());
        let req = r#"{"op":"heartbeat","budget_ms":500}"#;
        let pad = BOUND.saturating_add(1).checked_sub(req.len()).unwrap();
        let over = format!(
            "{}{req}\n{{\"op\":\"heartbeat\",\"budget_ms\":500}}\n",
            " ".repeat(pad)
        );
        client.write_all(over.as_bytes()).unwrap();
        client.shutdown(std::net::Shutdown::Write).unwrap();
        let raw = read_reply(&mut reader).expect("oversized line must get one error reply");
        match serde_json::from_str::<Answer>(&raw).unwrap() {
            Answer::Err(message) => {
                assert!(
                    message.contains("4096"),
                    "oversized error must name the bound: {message}"
                );
            }
            other => panic!("oversized line must answer Answer::Err, got {other:?}"),
        }
        assert_eq!(
            read_reply(&mut reader),
            None,
            "connection must close after the oversized error"
        );
        worker.join().unwrap();

        // 1 MiB without a newline: answered with the error and closed before
        // the stream's bytes are drained into memory.
        let (client, server_end) = UnixStream::pair().unwrap();
        let small: libc::c_int = 16 * 1024;
        for fd in [client.as_raw_fd(), server_end.as_raw_fd()] {
            for opt in [libc::SO_SNDBUF, libc::SO_RCVBUF] {
                // SAFETY: valid open socket descriptor and integer buffer size.
                unsafe {
                    libc::setsockopt(
                        fd,
                        libc::SOL_SOCKET,
                        opt,
                        (&raw const small).cast(),
                        u32::try_from(size_of::<libc::c_int>()).unwrap(),
                    );
                }
            }
        }
        let beat = Arc::clone(&server.beat);
        let ping = server.ping.clone();
        let worker = std::thread::spawn(move || answer(server_end, &beat, &ping));
        let mut reader = BufReader::new(client.try_clone().unwrap());
        let writer = std::thread::spawn(move || {
            let mut client = client;
            let chunk = [b'a'; 4096];
            let mut written = 0_usize;
            while written < 1024 * 1024 {
                match client.write(&chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => written = written.saturating_add(n),
                }
            }
            let _ = client.shutdown(std::net::Shutdown::Write);
            written
        });
        let raw = read_reply(&mut reader).expect("1 MiB line must get one error reply");
        match serde_json::from_str::<Answer>(&raw).unwrap() {
            Answer::Err(message) => {
                assert!(
                    message.contains("4096"),
                    "1 MiB error must name the bound: {message}"
                );
            }
            other => panic!("1 MiB line must answer Answer::Err, got {other:?}"),
        }
        assert_eq!(read_reply(&mut reader), None);
        worker.join().unwrap();
        let written = writer.join().unwrap();
        assert!(
            written < 1024 * 1024,
            "reader buffered/drained all {written} bytes instead of stopping at the bound"
        );
    }
}
