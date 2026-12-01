//! Waiting in tests without racing the runner.
//!
//! A test that waits for a worker, daemon, socket or event should finish as soon as the thing it
//! waits for happens, and fail only when it never does. A short fixed deadline instead turns a busy
//! CI runner into a failure. Every helper here waits against one workspace-wide [`hang_bound`],
//! polls or blocks until its condition holds, and panics with a message naming what it was waiting
//! for once the bound runs out.
//!
//! Timing the product itself implements or promises (a timeout under test, a latency budget) is not
//! a hang and does not belong here.
//!
//! - [`wait_until`] polls a condition; [`wait_for`] polls until a probe yields   a value.
//! - [`recv`] receives from a [`std::sync::mpsc::Receiver`].
//! - [`within`] awaits a future on any executor.
//! - [`exited`] blocks until a process has ended.
//! - [`hang_bound`] and [`hang_deadline`] serve waits the helpers do not fit,   such as a socket's
//!   read timeout.

#![allow(
    clippy::panic,
    clippy::expect_used,
    reason = "test support: failing the calling test is the point"
)]

use std::collections::VecDeque;
use std::fmt::Display;
use std::future::{Future, IntoFuture};
use std::panic::Location;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::thread;
use std::time::{Duration, Instant};
use tilo_lock::MutexRecover as _;

/// Overrides [`hang_bound`] with a whole number of seconds, for example to wait longer under a
/// debugger or to fail faster while bisecting a hang.
pub const HANG_BOUND_ENV: &str = "TILO_TEST_HANG_BOUND_SECS";

/// The bound when [`HANG_BOUND_ENV`] is unset. It only has to catch a test that stopped: nextest
/// reports one as slow after thirty seconds of the ci profile and kills it after sixteen of those,
/// so the helper's message still comes first. Five minutes, because a machine running the whole
/// suite is shared with every other check on it, and a test that starts a desktop there can spend
/// two minutes merely getting its first frame — one that is progressing must not be called hung.
/// A wait started so late that this bound would outlive the runner's own clock runs out with the
/// runner's clock instead ([`hang_deadline`]), so the message comes first either way.
pub const DEFAULT_HANG_BOUND: Duration = Duration::from_secs(300);

const POLL_MIN: Duration = Duration::from_millis(1);
const POLL_MAX: Duration = Duration::from_millis(20);

/// How long any test waits for something before calling it hung.
pub fn hang_bound() -> Duration {
    static BOUND: OnceLock<Duration> = OnceLock::new();
    *BOUND.get_or_init(|| match std::env::var(HANG_BOUND_ENV) {
        Ok(secs) => Duration::from_secs(secs.trim().parse().unwrap_or_else(|_| {
            panic!("{HANG_BOUND_ENV}={secs:?} is not a whole number of seconds")
        })),
        Err(_) => DEFAULT_HANG_BOUND,
    })
}

/// How long the ci profile's `slow-timeout` gives a test before nextest kills it: sixteen periods
/// of thirty seconds, less ten for the report to be written. A wait that outlives this dies with
/// the process and leaves no message at all, so a wait the bound says must fail still fails with
/// its reason, however much of its test's patience the setup before it spent.
const RUNNER_GIVES_UP: Duration = Duration::from_secs(470);

/// When nextest kills a test under the ci profile: sixteen periods of thirty seconds.
const RUNNER_KILLS: Duration = Duration::from_secs(480);

/// How long before [`RUNNER_KILLS`] a blocking read gives up, so its panic is written before the
/// process dies.
const LAST_WORDS: Duration = Duration::from_secs(2);

pub fn hang_deadline() -> Instant {
    let now = Instant::now();
    let suites = now
        .checked_add(hang_bound())
        .expect("the hang bound fits in an Instant");
    let deadline = started()
        .and_then(|started| started.checked_add(RUNNER_GIVES_UP))
        .map_or(suites, |killed| suites.min(killed));
    whole_test().map_or(deadline, |whole| deadline.min(whole))
}

/// The end [`whole_test_within`] set for every wait of this process, if a test set one.
static WHOLE_TEST: OnceLock<Instant> = OnceLock::new();

/// End every wait this test starts from now on by `limit` from now, all of them together: a test
/// whose steps each wait for something that should come within seconds fails inside `limit` when
/// one never comes, rather than after a bound per wait, one after another. Each test runs in a
/// process of its own under nextest; in a process that runs several, the first test that set it
/// sets it for all of them.
pub fn whole_test_within(limit: Duration) {
    let end = Instant::now()
        .checked_add(limit)
        .expect("the test's limit fits in an Instant");
    let _ = WHOLE_TEST.set(end);
}

fn whole_test() -> Option<Instant> {
    WHOLE_TEST.get().copied()
}

/// How long a blocking read started now may take: the suite's bound, ending just before the runner
/// kills this test. A socket read or a receive bounded by this fails with what it waited for, where
/// one bounded by [`hang_bound`] alone and started late dies with the process and says nothing.
/// It ends after [`hang_deadline`]: a wait that ran out there still reads what its report says.
pub fn hang_left() -> Duration {
    let now = Instant::now();
    let suites = now
        .checked_add(hang_bound())
        .expect("the hang bound fits in an Instant");
    let read_until = started()
        .and_then(|started| started.checked_add(RUNNER_KILLS.saturating_sub(LAST_WORDS)))
        .map_or(suites, |killed| suites.min(killed));
    left(whole_test().map_or(read_until, |whole| read_until.min(whole)))
}

/// The time a wait started now may take: the suite's bound, no more than what is left of what the
/// runner gives this test's process.
fn left(deadline: Instant) -> Duration {
    deadline.saturating_duration_since(Instant::now())
}

/// When this test's process started, where the system says: `/proc` keeps the process's own age,
/// and the runner's clock starts with the process, not with the test's first wait. Nothing says
/// it when no runner gives a test a clock of its own: a test run by hand waits as long as the
/// bound is, a debugger included.
#[cfg(target_os = "linux")]
fn started() -> Option<Instant> {
    static STARTED: OnceLock<Option<Instant>> = OnceLock::new();
    *STARTED.get_or_init(|| {
        // Nextest starts each test in a process of its own and kills it at the profile's
        // `slow-timeout`. Any other runner, and a test binary started by hand, keeps the bound
        // alone.
        std::env::var_os("NEXTEST_RUN_ID")?;
        let age = std::fs::read_to_string("/proc/self/stat")
            .ok()
            .and_then(|stat| {
                // The process's name stands in parentheses and may hold anything, spaces and
                // parentheses included: the fields after it start at its last `)`.
                let (_, fields) = stat.rsplit_once(')')?;
                let ticks: u64 = fields.split_whitespace().nth(19)?.parse().ok()?;
                let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
                let field = uptime.split_whitespace().next()?;
                let (whole, fraction) = field.split_once('.').unwrap_or((field, ""));
                let mut milliseconds = [b'0'; 3];
                for (slot, digit) in milliseconds.iter_mut().zip(fraction.bytes()) {
                    *slot = digit;
                }
                let uptime_ms = whole
                    .parse::<u64>()
                    .ok()?
                    .saturating_mul(1_000)
                    .saturating_add(std::str::from_utf8(&milliseconds).ok()?.parse().ok()?);
                // SAFETY: sysconf reads a constant of the system, and this name is one of its own.
                let per_second = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
                let per_second = u64::try_from(per_second).ok().filter(|rate| *rate > 0)?;
                let born_ms = ticks
                    .saturating_mul(1_000)
                    .checked_div(per_second)
                    .unwrap_or(0);
                Some(Duration::from_millis(uptime_ms.saturating_sub(born_ms)))
            })?;
        Instant::now().checked_sub(age)
    })
}

/// Nothing here says when this process started: waits keep the suite's bound alone.
#[cfg(not(target_os = "linux"))]
const fn started() -> Option<Instant> {
    None
}

#[track_caller]
fn hung(what: &dyn Display, deadline: Instant) -> ! {
    let suites = hang_bound();
    assert!(
        whole_test().is_none_or(|whole| whole > deadline),
        "gave up waiting for {what}: this test has used the whole time it gives all of its steps \
         together"
    );
    // Whether the runner's clock, rather than the suite's bound, is what the wait ran out of:
    // then no bound the environment sets reaches past the runner.
    let capped = started()
        .and_then(|started| started.checked_add(RUNNER_GIVES_UP))
        .is_some_and(|killed| killed <= deadline);
    assert!(
        !capped,
        "gave up waiting for {what}: this test has used the time the runner gives it before it is \
         killed ({RUNNER_GIVES_UP:?}), and a wait that must fail says so before then (set \
         {HANG_BOUND_ENV} to a smaller bound to find where it stops sooner)"
    );
    panic!(
        "gave up waiting for {what} after {suites:?}; it looks hung (set {HANG_BOUND_ENV} to wait longer)"
    )
}

/// Poll `condition` until it holds.
#[track_caller]
pub fn wait_until(what: impl Display, mut condition: impl FnMut() -> bool) {
    wait_for(what, || condition().then_some(()));
}

/// Poll `probe` until it returns a value, and return that value.
#[track_caller]
pub fn wait_for<T>(what: impl Display, mut probe: impl FnMut() -> Option<T>) -> T {
    let deadline = hang_deadline();
    let mut pause = POLL_MIN;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        let now = Instant::now();
        if now >= deadline {
            hung(&what, deadline);
        }
        thread::sleep(pause.min(deadline.saturating_duration_since(now)));
        pause = pause.saturating_mul(2).min(POLL_MAX);
    }
}

/// [`wait_for`], giving up after `bound` rather than the suite's hang bound: for a condition
/// that must hold promptly once its cause is gone, as an address a stopped server frees.
#[track_caller]
pub fn wait_for_within<T>(
    what: impl Display,
    bound: Duration,
    mut probe: impl FnMut() -> Option<T>,
) -> T {
    let began = Instant::now();
    let own = began
        .checked_add(bound)
        .expect("the bound fits in an Instant");
    // A test bounded as a whole ([`whole_test_within`]) ends this wait by then too.
    let deadline = whole_test().map_or(own, |whole| own.min(whole));
    let mut pause = POLL_MIN;
    loop {
        if let Some(value) = probe() {
            return value;
        }
        let now = Instant::now();
        assert!(
            now < deadline,
            "gave up waiting for {what} after {:?}",
            now.saturating_duration_since(began)
        );
        thread::sleep(pause.min(deadline.saturating_duration_since(now)));
        pause = pause.saturating_mul(2).min(POLL_MAX);
    }
}

#[track_caller]
pub fn recv<T>(what: impl Display, receiver: &Receiver<T>) -> T {
    let deadline = hang_deadline();
    match receiver.recv_timeout(left(deadline)) {
        Ok(value) => value,
        Err(RecvTimeoutError::Timeout) => hung(&what, deadline),
        Err(RecvTimeoutError::Disconnected) => {
            panic!("every sender was dropped while waiting for {what}")
        }
    }
}

/// Block until the process `pid` has ended, through a pidfd: no polling, and the wait returns the
/// moment it exits. A process that is already gone has ended.
#[cfg(target_os = "linux")]
#[track_caller]
pub fn exited(what: impl Display, pid: u32) {
    use std::os::fd::{AsRawFd as _, FromRawFd as _, OwnedFd};

    let pid = libc::pid_t::try_from(pid).expect("a pid fits a pid_t");
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor this process owns, or
    // -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let Ok(fd) = i32::try_from(fd) else {
        panic!("pidfd_open returned {fd}");
    };
    if fd < 0 {
        let error = std::io::Error::last_os_error();
        assert_eq!(
            error.raw_os_error(),
            Some(libc::ESRCH),
            "no pidfd for {what}: {error}"
        );
        return;
    }
    // SAFETY: the kernel just returned this descriptor, and nothing else owns it.
    let pidfd = unsafe { OwnedFd::from_raw_fd(fd) };
    let mut poll = libc::pollfd {
        fd: pidfd.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let deadline = hang_deadline();
    let timeout = i32::try_from(left(deadline).as_millis()).unwrap_or(i32::MAX);
    loop {
        // SAFETY: one valid pollfd, which outlives the call.
        match unsafe { libc::poll(&raw mut poll, 1, timeout) } {
            0 => hung(&what, deadline),
            -1 if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
            -1 => panic!("waiting for {what}: {}", std::io::Error::last_os_error()),
            _ => return,
        }
    }
}

/// Await `future` to completion on whatever executor polls it.
///
/// The bound starts at the first poll and is kept by a wall-clock timer thread, so it holds under a
/// paused or mocked runtime clock too.
#[track_caller]
pub fn within<F: IntoFuture>(what: impl Display, future: F) -> Within<F::IntoFuture> {
    Within {
        future: Box::pin(future.into_future()),
        what: what.to_string(),
        caller: Location::caller(),
        alarm: None,
    }
}

#[must_use = "futures do nothing unless awaited"]
pub struct Within<F> {
    future: Pin<Box<F>>,
    what: String,
    caller: &'static Location<'static>,
    alarm: Option<Arc<Alarm>>,
}

impl<F: Future> Future for Within<F> {
    type Output = F::Output;

    fn poll(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<F::Output> {
        if let Poll::Ready(value) = self.future.as_mut().poll(cx) {
            return Poll::Ready(value);
        }
        let alarm = self
            .alarm
            .get_or_insert_with(|| Alarm::set(hang_deadline()));
        assert!(
            !alarm.rung(cx.waker()),
            "gave up waiting for {} (awaited at {}) after {:?}; it looks hung (set {HANG_BOUND_ENV} to wait longer)",
            self.what,
            self.caller,
            hang_bound()
        );
        Poll::Pending
    }
}

/// A wake-up at a wall-clock instant, rung by the one timer thread.
struct Alarm {
    rung: AtomicBool,
    waker: Mutex<Option<Waker>>,
}

impl Alarm {
    fn set(at: Instant) -> Arc<Self> {
        let alarm = Arc::new(Self {
            rung: AtomicBool::new(false),
            waker: Mutex::new(None),
        });
        let timer = timer();
        timer
            .alarms
            .lock_recover()
            .push_back((at, Arc::downgrade(&alarm)));
        timer.changed.notify_one();
        alarm
    }

    fn rung(&self, waker: &Waker) -> bool {
        let mut slot = self.waker.lock_recover();
        match slot.as_mut() {
            Some(current) if current.will_wake(waker) => {}
            _ => *slot = Some(waker.clone()),
        }
        drop(slot);
        self.rung.load(Ordering::Acquire)
    }

    fn ring(&self) {
        self.rung.store(true, Ordering::Release);
        let waker = self.waker.lock_recover().take();
        if let Some(waker) = waker {
            waker.wake();
        }
    }
}

struct Timer {
    alarms: Mutex<VecDeque<(Instant, Weak<Alarm>)>>,
    changed: Condvar,
}

fn timer() -> &'static Timer {
    static TIMER: OnceLock<&'static Timer> = OnceLock::new();
    TIMER.get_or_init(|| {
        let timer: &'static Timer = Box::leak(Box::new(Timer {
            alarms: Mutex::new(VecDeque::new()),
            changed: Condvar::new(),
        }));
        thread::Builder::new()
            .name("tilo-test-env hang timer".into())
            .spawn(move || timer.run())
            .expect("spawn the hang timer thread");
        timer
    })
}

impl Timer {
    fn run(&self) {
        let mut alarms = self.alarms.lock_recover();
        loop {
            let now = Instant::now();
            // A finished wait drops its alarm; forget it here.
            alarms.retain(|(_, alarm)| alarm.strong_count() > 0);
            let mut next = None::<Instant>;
            alarms.retain(|(at, alarm)| {
                if *at > now {
                    next = Some(next.map_or(*at, |next| next.min(*at)));
                    return true;
                }
                if let Some(alarm) = alarm.upgrade() {
                    alarm.ring();
                }
                false
            });
            alarms = match next {
                Some(at) => {
                    self.changed
                        .wait_timeout(alarms, at.saturating_duration_since(now))
                        .unwrap_or_else(PoisonError::into_inner)
                        .0
                }
                None => self
                    .changed
                    .wait(alarms)
                    .unwrap_or_else(PoisonError::into_inner),
            };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::pin::pin;
    use std::sync::mpsc;
    use std::task::Wake;

    struct Flag(AtomicBool);

    impl Wake for Flag {
        fn wake(self: Arc<Self>) {
            self.0.store(true, Ordering::Release);
        }
    }

    fn block_on<F: Future>(future: F) -> F::Output {
        struct Unpark(thread::Thread);
        impl Wake for Unpark {
            fn wake(self: Arc<Self>) {
                self.0.unpark();
            }
        }
        let waker = Waker::from(Arc::new(Unpark(thread::current())));
        let mut cx = Context::from_waker(&waker);
        let mut future = pin!(future);
        loop {
            if let Poll::Ready(value) = future.as_mut().poll(&mut cx) {
                return value;
            }
            thread::park();
        }
    }

    fn panic_message(result: thread::Result<()>) -> String {
        let payload = result.expect_err("the wait should have panicked");
        payload
            .downcast_ref::<String>()
            .cloned()
            .or_else(|| payload.downcast_ref::<&str>().map(|s| (*s).to_owned()))
            .unwrap_or_default()
    }

    /// Each helper returns as soon as its condition holds, and fails naming what it waited for when
    /// the other side is gone.
    #[test]
    fn helpers_return_on_the_event_and_name_what_they_waited_for() {
        let mut polls = 0;
        wait_until("the third poll", || {
            polls += 1;
            polls == 3
        });
        assert_eq!(polls, 3);

        let (tx, rx) = mpsc::channel();
        let sender = thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            tx.send(7).unwrap();
        });
        assert_eq!(recv("the worker's answer", &rx), 7);
        sender.join().unwrap();
        let message = panic_message(std::panic::catch_unwind(|| {
            recv("the worker's second answer", &rx);
        }));
        assert!(message.contains("the worker's second answer"), "{message}");

        let found = wait_for("a value", {
            let started = Instant::now();
            move || (started.elapsed() > Duration::from_millis(5)).then_some("ready")
        });
        assert_eq!(found, "ready");

        let (tx, rx) = mpsc::channel::<()>();
        let answer = block_on(within("the ready future", async {
            tx.send(()).unwrap();
            42
        }));
        assert_eq!(answer, 42);
        rx.recv().unwrap();
    }

    /// An alarm rings its waker once its instant passes, and an alarm whose wait finished first is
    /// forgotten without ringing.
    #[test]
    fn alarms_ring_at_their_instant_and_dropped_ones_are_forgotten() {
        let flag = Arc::new(Flag(AtomicBool::new(false)));
        let waker = Waker::from(flag.clone());
        let dropped = Alarm::set(Instant::now());
        drop(dropped);
        let alarm = Alarm::set(Instant::now() + Duration::from_millis(10));
        assert!(!alarm.rung(&waker));
        wait_until("the alarm", || flag.0.load(Ordering::Acquire));
        assert!(alarm.rung(&waker));
    }
}
