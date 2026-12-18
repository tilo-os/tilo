//! Handing the heap a closed window freed back to the kernel.
//! glibc keeps memory it has been given back. A whole-frame buffer freed after the allocator's
//! dynamic mmap threshold rose past its size stays inside the arena it came from, and an arena
//! returns only the free space at its very top. So after a window closed, its frames, its atlas
//! space and the converted copies of its pixels stayed resident.
//! Closing a window is when a lot is freed at once, so a close asks for one `malloc_trim(0)` ,
//! which walks every arena and releases each whole free page. The trim runs on a thread of its own,
//! never the compositor's: it takes each arena's lock while it walks it. It waits until the closes
//! have settled (a client often destroys several surfaces in a row) and runs at most once per
//! `MIN_INTERVAL` . Between requests the thread sleeps on a condition variable, so an idle session
//! never wakes for it.
//! Between closes the session's memory can still run short, so the same trim is asked for when the
//! session's cgroup reports memory pressure ([`watch_pressure`], a PSI trigger the thread blocks
//! on, never a timer) and when the compositor goes quiet after work ([`request_when_quiet`]).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

/// Quiet time after the last request before trimming.
const SETTLE: Duration = Duration::from_secs(1);
/// Longest a request waits for quiet: a client that destroys surfaces continuously must not
/// postpone the trim forever.
const MAX_DELAY: Duration = Duration::from_secs(5);
/// Shortest time between two trims.
const MIN_INTERVAL: Duration = Duration::from_secs(10);
/// How long after the compositor starts its startup work (identity, network,
/// search, font warm-up) has freed its scratch, for the one trim that returns
/// it.
pub const STARTUP_SETTLED: Duration = Duration::from_secs(30);
/// How long the compositor stays quiet after work before a quiet trim ([`request_when_quiet`]).
const QUIET_SETTLE: Duration = Duration::from_secs(2);
/// How often a trim held back for an app's open looks again: a launch shows in tens of
/// milliseconds.
const HOLD_RETRY: Duration = Duration::from_millis(50);
/// How long a trim is held back for an app's open before it runs anyway: an open that installs
/// first takes seconds, and the heap can wait that long; a launch whose window never comes must
/// not keep it forever.
const HOLD_FOR_OPENS: Duration = Duration::from_secs(10);

/// `instant` plus `duration` ; an instant past the clock's range stays put.
fn after(instant: Instant, duration: Duration) -> Instant {
    instant.checked_add(duration).unwrap_or(instant)
}

/// Requests not yet served, and when the last trim ran.
#[derive(Debug, Default)]
struct Schedule {
    /// First and latest request since the last trim.
    pending: Option<(Instant, Instant)>,
    /// The earliest trim asked for at a set time ([`request_after`]).
    later: Option<Instant>,
    /// When the compositor last went quiet after work ([`request_when_quiet`]).
    quiet: Option<Instant>,
    last_trim: Option<Instant>,
    /// A trim taken off the schedule is running.
    trimming: bool,
    /// The running trim serves a set-time request ([`request_after`]).
    serving_set_time: bool,
    /// Since when a due trim has been held back for a window on its way to its first frame
    /// ([`HOLD_FOR_OPENS`]): the compositor allocates the whole way there, and a trim takes every
    /// arena's lock while it walks them.
    held: Option<Instant>,
    /// When a held trim looks again ([`HOLD_RETRY`]): after each refusal, so the trimmer never
    /// spins on a request that keeps coming due.
    retry: Option<Instant>,
}

impl Schedule {
    fn request(&mut self, now: Instant) {
        let first = self.pending.map_or(now, |(first, _)| first);
        self.pending = Some((first, now));
    }

    fn request_at(&mut self, at: Instant) {
        self.later = Some(self.later.map_or(at, |later| later.min(at)));
    }

    fn request_quiet(&mut self, now: Instant) {
        self.quiet = Some(now);
    }

    /// When the pending requests are served; `None` with nothing pending.
    fn due(&self) -> Option<Instant> {
        let settled = self
            .pending
            .map(|(first, last)| after(last, SETTLE).min(after(first, MAX_DELAY)));
        let quiet = self.quiet.map(|quiet| after(quiet, QUIET_SETTLE));
        let soonest = [settled, self.later, quiet].into_iter().flatten().min()?;
        // A request that came due while an app was opening is looked at again rather than served
        // until that open is over.
        let soonest = self.retry.map_or(soonest, |retry| soonest.max(retry));
        Some(
            self.last_trim
                .map_or(soonest, |trimmed| soonest.max(after(trimmed, MIN_INTERVAL))),
        )
    }

    /// Whether to trim at `now` ; if so, the requests due by then count as served.
    fn take(&mut self, now: Instant) -> bool {
        if self.due().is_none_or(|due| due > now) {
            return false;
        }
        // An app's window is on its way to the frame it maps on: its process, that frame and the
        // session's own drawing allocate the whole way, and `malloc_trim` takes every arena's lock
        // while it walks them, which holds the loop off the frame the window opens on. The trim
        // waits for the window to come, and runs anyway once one has taken longer than an open may.
        if tilo_startup_metrics::launch_awaiting_its_window() {
            let held = *self.held.get_or_insert(now);
            if now.duration_since(held) < HOLD_FOR_OPENS {
                self.retry = Some(after(now, HOLD_RETRY));
                return false;
            }
        }
        self.held = None;
        self.retry = None;
        if self.due().is_some_and(|due| due <= now) {
            self.pending = None;
            self.serving_set_time = self.later.is_some_and(|later| later <= now);
            if self.serving_set_time {
                self.later = None;
            }
            self.quiet = None;
            self.last_trim = Some(now);
            self.trimming = true;
            return true;
        }
        false
    }
}

struct Trimmer {
    schedule: Mutex<Schedule>,
    wake: Condvar,
}

static TRIMMER: OnceLock<Option<&'static Trimmer>> = OnceLock::new();
static TRIMS: AtomicU64 = AtomicU64::new(0);
static STARTUP_TRIMMED: AtomicBool = AtomicBool::new(false);

/// The PSI trigger asked of the session's cgroup: some task stalled on memory for 200 ms within a 2
/// s window (an unprivileged trigger's window is a multiple of 2 s).
const PRESSURE_TRIGGER: &str = "some 200000 2000000";

/// The cgroup v2 path in `/proc/self/cgroup` 's text (`0::/user.slice/...`).
fn own_cgroup(text: &str) -> Option<&str> {
    text.lines()
        .find_map(|line| line.strip_prefix("0::"))
        .map(str::trim)
        .filter(|path| path.starts_with('/'))
}

/// Ask for a trim whenever the session's cgroup reports memory pressure: a thread that blocks on a
/// PSI trigger of the cgroup's `memory.pressure` and wakes only when the kernel says tasks stall on
/// memory. Without PSI (or a cgroup that refuses the trigger) nothing is watched.
fn watch_pressure() {
    #[cfg(target_os = "linux")]
    {
        use std::io::Write as _;
        use std::os::fd::AsRawFd as _;

        let Some(path) = std::fs::read_to_string("/proc/self/cgroup")
            .ok()
            .as_deref()
            .and_then(own_cgroup)
            .map(|cgroup| format!("/sys/fs/cgroup{cgroup}/memory.pressure"))
        else {
            return;
        };
        let mut file = match std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(file) => file,
            Err(error) => {
                tracing::debug!(%error, path, "no memory pressure trigger; trims follow closes only");
                return;
            }
        };
        if let Err(error) = file.write_all(PRESSURE_TRIGGER.as_bytes()) {
            tracing::debug!(%error, path, "memory pressure trigger refused; trims follow closes only");
            return;
        }
        let spawned = std::thread::Builder::new()
            .name("tilo-mem-pressure".into())
            .spawn(move || {
                let mut poll = libc::pollfd {
                    fd: file.as_raw_fd(),
                    events: libc::POLLPRI,
                    revents: 0,
                };
                loop {
                    // SAFETY: one valid pollfd that `file` keeps open for the loop.
                    let ready = unsafe { libc::poll(&raw mut poll, 1, -1) };
                    if ready < 0 {
                        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                        {
                            continue;
                        }
                        return;
                    }
                    if poll.revents & libc::POLLERR != 0 {
                        return; // the cgroup went away
                    }
                    if poll.revents & libc::POLLPRI != 0 {
                        log_milestone("memory-pressure");
                        request();
                    }
                }
            });
        if let Err(error) = spawned {
            tracing::warn!(%error, "memory pressure watch did not start");
        }
    }
}

/// Ask for freed heap to be returned soon: a window closed, or something else released a lot at
/// once. Cheap and non-blocking on the caller's thread; any number of requests within a few seconds
/// make one trim.
pub fn request() {
    let Some(trimmer) = trimmer() else {
        return;
    };
    trimmer
        .schedule
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .request(Instant::now());
    trimmer.wake.notify_one();
}

/// A window closed: its frames are gone for good.
pub fn window_closed() {
    request();
}

/// Ask for one trim `delay` from now, whatever is requested meanwhile: work that frees its scratch
/// at no single moment (a session's startup) is trimmed once it is over. The trim thread sleeps
/// until then, one wakeup.
pub fn request_after(delay: Duration) {
    let Some(trimmer) = trimmer() else {
        return;
    };
    trimmer
        .schedule
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .request_at(after(Instant::now(), delay));
    trimmer.wake.notify_one();
}

/// The compositor goes quiet after work (its startup, a burst of input): trim once it has stayed
/// quiet a moment. A later call replaces an earlier one not yet served, so work that keeps going
/// never trims mid-way.
pub fn request_when_quiet() {
    let Some(trimmer) = trimmer() else {
        return;
    };
    let (before, after) = {
        let mut schedule = trimmer
            .schedule
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let before = schedule.due();
        schedule.request_quiet(Instant::now());
        (before, schedule.due())
    };
    let moved = match (before, after) {
        // A trim the thread was not waiting for: it must wake to take it.
        (None, Some(_)) => true,
        // The request only postpones the trim. The thread's own timeout wakes it, which looks
        // again and sleeps to the later instant, so it is not woken for each pass.
        (Some(before), Some(after)) => after < before,
        _ => false,
    };
    if moved {
        trimmer.wake.notify_one();
    }
}

/// Whether the trim asked for at startup ([`request_after`]) has run, so startup's scratch is back
/// with the kernel.
pub fn startup_trimmed() -> bool {
    STARTUP_TRIMMED.load(Ordering::Acquire)
}

/// Trims run so far in this process.
pub fn trims_completed() -> u64 {
    TRIMS.load(Ordering::Acquire)
}

/// Whether a trim a close asked for is still to run, or a trim is running: what a reader of the
/// compositor's footprint after closing windows waits out. Never starts the trim thread.
pub fn close_trim_pending() -> bool {
    TRIMMER.get().copied().flatten().is_some_and(|trimmer| {
        let schedule = trimmer
            .schedule
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        schedule.pending.is_some() || schedule.trimming
    })
}

fn trimmer() -> Option<&'static Trimmer> {
    *TRIMMER.get_or_init(|| {
        if !supported() {
            return None;
        }
        let trimmer: &'static Trimmer = Box::leak(Box::new(Trimmer {
            schedule: Mutex::new(Schedule::default()),
            wake: Condvar::new(),
        }));
        match std::thread::Builder::new()
            .name("tilo-heap-trim".into())
            .spawn(move || serve(trimmer))
        {
            Ok(_) => {
                watch_pressure();
                Some(trimmer)
            }
            Err(error) => {
                tracing::warn!(%error, "heap trim thread did not start; freed heap stays in glibc");
                None
            }
        }
    })
}

fn serve(trimmer: &'static Trimmer) {
    let mut schedule = trimmer
        .schedule
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    loop {
        let now = Instant::now();
        if schedule.take(now) {
            drop(schedule);
            trim();
            schedule = trimmer
                .schedule
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            schedule.trimming = false;
            if schedule.serving_set_time {
                STARTUP_TRIMMED.store(true, Ordering::Release);
            }
            TRIMS.fetch_add(1, Ordering::AcqRel);
            continue;
        }
        schedule = match schedule.due() {
            None => trimmer
                .wake
                .wait(schedule)
                .unwrap_or_else(PoisonError::into_inner),
            Some(due) => {
                trimmer
                    .wake
                    .wait_timeout(schedule, due.saturating_duration_since(now))
                    .unwrap_or_else(PoisonError::into_inner)
                    .0
            }
        };
    }
}

const fn supported() -> bool {
    cfg!(all(target_os = "linux", target_env = "gnu"))
}

/// One `HEAP-MILESTONE` line for the session log: glibc's heap in use and free, the process's
/// anonymous RSS and the machine's available memory, at `what` (the compositor's start, its first
/// frame, each trim). The vm-acceptance memory checks quote these lines, so an over-budget
/// compositor says when its heap grew; `heap_free_mib` is the allocator's few tens of MiB and
/// `mem_available_mib` the machine's.
pub fn log_milestone(what: &str) {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        use std::io::Write as _;

        // SAFETY: mallinfo2 only reads allocator statistics; it takes no
        // arguments and returns a plain struct by value.
        let info = unsafe { libc::mallinfo2() };
        let mib = |bytes: usize| bytes >> 20;
        // A late trim can outlive the session log reader during shutdown.
        // Losing a measurement must never panic the compositor.
        let _ = writeln!(
            std::io::stderr(),
            "HEAP-MILESTONE what={what} in_use_mib={} heap_free_mib={} rss_anon_mib={} mem_available_mib={}",
            mib(info.uordblks),
            mib(info.fordblks),
            rss_anon_kib().map_or_else(|| "-".to_owned(), |kib| (kib >> 10).to_string()),
            mem_available_kib().map_or_else(|| "-".to_owned(), |kib| (kib >> 10).to_string()),
        );
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    let _ = what;
}

/// Return every whole free page in every arena to the kernel.
fn trim() {
    let start = Instant::now();
    let before = rss_anon_kib();
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: malloc_trim only releases memory the allocator holds free; it
    // takes each arena's own lock, so it is safe beside other threads.
    unsafe {
        libc::malloc_trim(0);
    }
    log_milestone("trim");
    tracing::debug!(
        elapsed = ?start.elapsed(),
        rss_anon_before_kib = ?before,
        rss_anon_after_kib = ?rss_anon_kib(),
        "returned freed heap to the kernel"
    );
}

/// This process's anonymous resident memory, in KiB, for the log line.
fn rss_anon_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/self/status")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("RssAnon:")?
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse()
                .ok()
        })
}

/// The machine's available memory, in KiB: what its kernel could give a new allocation without
/// reclaiming, beside the compositor's own heap.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn mem_available_kib() -> Option<u64> {
    std::fs::read_to_string("/proc/meminfo")
        .ok()?
        .lines()
        .find_map(|line| {
            line.strip_prefix("MemAvailable:")?
                .trim()
                .trim_end_matches("kB")
                .trim()
                .parse()
                .ok()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The milestone says the machine's available memory beside the allocator's free heap.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_milestone_names_the_machines_memory_apart_from_the_heaps() {
        assert!(mem_available_kib().is_some_and(|kib| kib > 0));
    }

    tilo_test_env::scenario! {
        /// When freed heap goes back to the kernel.
        fn heap_trims_are_scheduled_apart_and_watch_their_own_cgroup;

        phase the_pressure_watch_reads_its_own_cgroup;
        {
            assert_eq!(
                own_cgroup("0::/user.slice/user-1001.slice/session-9.scope\n"),
                Some("/user.slice/user-1001.slice/session-9.scope")
            );
            assert_eq!(own_cgroup("1:name=systemd:/x\n"), None);
            assert_eq!(own_cgroup(""), None);
        }

        phase a_burst_of_closes_is_served_by_one_trim_once_it_settles;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            assert_eq!(schedule.due(), None);
            assert!(!schedule.take(start), "nothing was asked for");
            for millis in [0, 200, 400] {
                schedule.request(at(start, millis));
            }
            assert_eq!(schedule.due(), Some(at(start, 1_400)));
            assert!(!schedule.take(at(start, 1_399)));
            assert!(schedule.take(at(start, 1_400)));
            assert!(schedule.trimming);
            assert_eq!(schedule.due(), None, "the burst was served");
            assert!(!schedule.take(at(start, 9_000)));
        }

        phase requests_that_never_stop_still_trim_within_the_longest_delay;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            for millis in (0..=6_000).step_by(500) {
                schedule.request(at(start, millis));
            }
            assert_eq!(schedule.due(), Some(at(start, 5_000)));
        }

        phase trims_are_at_least_the_shortest_interval_apart;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            schedule.request(start);
            assert!(schedule.take(at(start, 1_000)));
            schedule.request(at(start, 2_000));
            assert_eq!(schedule.due(), Some(at(start, 11_000)));
            assert!(!schedule.take(at(start, 3_000)));
            assert!(schedule.take(at(start, 11_000)));
        }

        phase a_trim_asked_for_later_survives_the_trims_before_it;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            // The first frame asks for one now and one when startup is over.
            schedule.request(start);
            schedule.request_at(at(start, 30_000));
            assert_eq!(schedule.due(), Some(at(start, 1_000)));
            assert!(schedule.take(at(start, 1_000)));
            assert_eq!(
                schedule.due(),
                Some(at(start, 30_000)),
                "the later trim is still owed"
            );
            assert!(!schedule.take(at(start, 29_999)));
            assert!(schedule.take(at(start, 30_000)));
            assert_eq!(schedule.due(), None, "both were served");
        }

        phase a_quiet_trim_waits_for_the_last_quiet_moment_and_leaves_a_later_one_owed;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            schedule.request_at(at(start, 30_000));
            schedule.request_quiet(at(start, 4_000));
            schedule.request_quiet(at(start, 5_000));
            assert_eq!(
                schedule.due(),
                Some(at(start, 7_000)),
                "the last quiet moment counts"
            );
            assert!(schedule.take(at(start, 7_000)));
            assert_eq!(
                schedule.due(),
                Some(at(start, 30_000)),
                "startup's trim is still owed"
            );
            assert!(schedule.take(at(start, 30_000)));
            assert_eq!(schedule.due(), None);
        }

        phase a_trim_asked_for_later_keeps_the_shortest_interval;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            schedule.request(start);
            assert!(schedule.take(at(start, 1_000)));
            schedule.request_at(at(start, 2_000));
            assert_eq!(schedule.due(), Some(at(start, 11_000)));
        }

        phase a_trim_waits_for_an_apps_open_and_runs_once_its_window_maps;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            // An app is opening: its process, its first frame and the session's own drawing
            // allocate the whole way, and a trim takes every arena's lock over them.
            let opening = tilo_startup_metrics::launch_requested("so.tilo.test-opening");
            tilo_startup_metrics::launch_spawned(opening, 9_000);
            schedule.request(start);
            assert_eq!(schedule.due(), Some(at(start, 1_000)), "the settle is over");
            assert!(!schedule.take(at(start, 1_000)), "the trim waits for the open");
            assert_eq!(
                schedule.due(),
                Some(at(start, 1_050)),
                "and looks again in 50 ms"
            );
            assert!(!schedule.take(at(start, 1_050)));
            // The app's window maps: the trim runs.
            tilo_startup_metrics::launch_mapped("so.tilo.test-opening", 9_100, None);
            tilo_startup_metrics::launch_first_present(9_100, 1);
            assert!(schedule.take(at(start, 1_100)), "its window came");
        }

        phase a_trim_held_for_a_window_that_never_maps_runs_at_the_longest_hold;
        {
            let start = Instant::now();
            let mut schedule = Schedule::default();
            let launch = tilo_startup_metrics::launch_requested("so.tilo.test-never-shows");
            schedule.request(start);
            assert!(!schedule.take(at(start, 1_000)));
            assert_eq!(schedule.due(), Some(at(start, 1_050)));
            assert!(!schedule.take(at(start, 1_050)));
            assert!(
                schedule.take(at(start, 11_000)),
                "a window that never maps keeps the heap no longer than the hold"
            );
            tilo_startup_metrics::launch_failed(launch);
        }
    }

    /// A quiet request that only postpones a trim wakes the trim thread for nothing: an idle
    /// compositor asks on every pass that painted nothing, and each ask used to wake it.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    #[test]
    fn a_later_quiet_request_does_not_wake_the_trim_thread() {
        request_when_quiet();
        let tid = tilo_test_env::wait_for("the trim thread to be named", || {
            tilo_test_env::idle::live_named("tilo-heap-trim")
        });
        tilo_test_env::wait_until("the trim thread to sleep", || {
            tilo_test_env::idle::blocked(&tid)
        });
        let settled = tilo_test_env::idle::asleep_runs(&tid);
        for _ in 0..20 {
            std::thread::sleep(Duration::from_millis(10));
            request_when_quiet();
        }
        let woke = tilo_test_env::idle::asleep_runs(&tid).saturating_sub(settled);
        assert_eq!(
            woke, 0,
            "a request that only postpones the trim woke it {woke} times"
        );
    }

    fn at(start: Instant, millis: u64) -> Instant {
        after(start, Duration::from_millis(millis))
    }
}
