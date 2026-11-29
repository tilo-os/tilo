//! The part of a process that serves one person: an app runtime of its own, ended with the part,
//! so nothing the part spawned keeps what it used once it ends.
//!
//! What runs for the part outside its runtime (a follower on the app runtime, a thread of its
//! own) learns of the end through [`part_ended`], and each such wait holds the part until it is
//! dropped: the part's end waits for them to let go before its runtime shuts down, so a thread
//! still calling into the part finishes on a runtime that runs, and nothing the part used is
//! still held once [`Part::end`] returns.

use std::future::Future;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use tilo_lock::MutexRecover as _;
use tokio::sync::watch;

use crate::AppRuntime;

/// The part running now: its runtime, what says when it ends, and which part it is. The runtime is
/// kept for the process's life, so a borrow of it is as long as one of [`crate::app()`]: what it
/// keeps once its part ended is a handle to a runtime that is shut down, and nothing it ran.
struct Running {
    runtime: &'static AppRuntime,
    ended: watch::Receiver<Option<Duration>>,
    holds: Arc<Holds>,
    id: u64,
}

/// How many waits on the part's end ([`part_ended`]) are still held, and what wakes the part's
/// end when the last one lets go.
#[derive(Default)]
struct Holds {
    held: Mutex<usize>,
    released: Condvar,
}

impl Holds {
    fn hold(self: &Arc<Self>) -> Hold {
        let mut held = self.held.lock_recover();
        *held = held.saturating_add(1);
        drop(held);
        Hold(Arc::clone(self))
    }

    /// Wait until nothing holds the part, for at most `within`: how many still did then.
    fn released_within(&self, within: Duration) -> usize {
        let deadline = Instant::now().checked_add(within);
        let mut held = self.held.lock_recover();
        while *held > 0 {
            let left = deadline.map_or(Duration::MAX, |at| {
                at.saturating_duration_since(Instant::now())
            });
            if left.is_zero() {
                break;
            }
            held = self
                .released
                .wait_timeout(held, left)
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .0;
        }
        *held
    }
}

/// One wait on the part's end, which the part's end waits to be let go of.
struct Hold(Arc<Holds>);

impl Drop for Hold {
    fn drop(&mut self) {
        let mut held = self.0.held.lock_recover();
        *held = held.saturating_sub(1);
        if *held == 0 {
            self.0.released.notify_all();
        }
    }
}

static RUNNING: Mutex<Option<Running>> = Mutex::new(None);
static PARTS: AtomicU64 = AtomicU64::new(0);
/// How many tasks were still alive on the last part's runtime as it ended, after its stop: what
/// a test reads to say nothing the part spawned still runs.
static LAST_PART_TASKS: AtomicUsize = AtomicUsize::new(0);

/// A part of this process that serves one person, from [`Part::begin`] to [`Part::end`]. What it
/// spawns on [`part()`] and on runtimes that end with it ([`until_part_ends`]) is dropped when it
/// ends, and lets go of what it used: a part that starts next in the process finds nothing of it.
pub struct Part {
    ending: watch::Sender<Option<Duration>>,
    /// Tells the runtime's thread to shut the runtime down, once what waited on the end let go.
    shutting: watch::Sender<Option<Duration>>,
    driver: Option<std::thread::JoinHandle<()>>,
    holds: Arc<Holds>,
    id: u64,
}

impl Part {
    /// Begin a part: [`part()`] is its runtime until it ends.
    ///
    /// # Errors
    /// Its runtime's thread could not start.
    pub fn begin() -> std::io::Result<Self> {
        let (ending, ended) = watch::channel(None);
        let (shutting, mut until) = watch::channel(None);
        let (runtime, driver) = AppRuntime::driven("tilo-rt-part", move |runtime| {
            let within = runtime.block_on(async move {
                until
                    .wait_for(Option::is_some)
                    .await
                    .ok()
                    .and_then(|within| *within)
            });
            runtime.shutdown_timeout(within.unwrap_or_default());
        })?;
        let id = PARTS.fetch_add(1, Ordering::Relaxed).saturating_add(1);
        let runtime: &'static AppRuntime = Box::leak(Box::new(runtime));
        let holds = Arc::new(Holds::default());
        *RUNNING.lock_recover() = Some(Running {
            runtime,
            ended,
            holds: Arc::clone(&holds),
            id,
        });
        Ok(Self {
            ending,
            shutting,
            driver: Some(driver),
            holds,
            id,
        })
    }

    /// End the part: what waits on its end ([`part_ended`]) is told and let go of, waiting at most
    /// `within` for it; then its tasks are dropped, waiting at most `within` for the blocking calls
    /// among them, and every runtime that ends with it ends.
    pub fn end(mut self, within: Duration) {
        self.finish(within);
    }

    fn finish(&mut self, within: Duration) {
        // A part ended already is not ended again as it drops.
        if self.driver.is_none() {
            return;
        }
        let runtime = {
            let mut running = RUNNING.lock_recover();
            // Only this part's own entry goes: a part that began after this one, if any, runs now.
            match running.as_ref() {
                Some(now) if now.id == self.id => running.take(),
                _ => None,
            }
        };
        self.ending.send_replace(Some(within));
        let held = self.holds.released_within(within);
        if held > 0 {
            tracing::warn!(
                held,
                ?within,
                "what waited on this part's end did not let go of it in time; its runtime ends under it"
            );
        }
        self.shutting.send_replace(Some(within));
        if let Some(driver) = self.driver.take() {
            let _ = driver.join();
        }
        if let Some(running) = runtime {
            LAST_PART_TASKS.store(
                running.runtime.handle().metrics().num_alive_tasks(),
                Ordering::Relaxed,
            );
        }
    }
}

impl Drop for Part {
    fn drop(&mut self) {
        self.finish(Duration::ZERO);
    }
}

/// The runtime of the part running now, or the app runtime where none runs.
pub fn part() -> &'static AppRuntime {
    match &*RUNNING.lock_recover() {
        Some(running) => running.runtime,
        None => crate::app(),
    }
}

/// [`part()`], or why this process has no runtime to run on: the part's where one runs, else the
/// app runtime what [`crate::try_app`] makes.
///
/// # Errors
/// [`crate::try_app`]'s.
pub fn try_part() -> Result<&'static AppRuntime, crate::Error> {
    if let Some(running) = &*RUNNING.lock_recover() {
        return Ok(running.runtime);
    }
    crate::try_app()
}

/// How many tasks were alive on the last part's runtime once it ended: zero when nothing the part
/// spawned outlived it.
#[must_use]
pub fn last_part_tasks() -> usize {
    LAST_PART_TASKS.load(Ordering::Relaxed)
}

/// Resolves when the part running now ends; never where none runs.
///
/// The wait holds the part until it is dropped: the part's end waits for it to let go before the
/// part's runtime shuts down. Keep it while the work it ends still calls into the part, and drop
/// it with whatever that work kept.
pub fn part_ended() -> impl Future<Output = ()> + Send + Unpin + 'static {
    let (ended, hold) = RUNNING
        .lock_recover()
        .as_ref()
        .map(|running| (running.ended.clone(), running.holds.hold()))
        .unzip();
    PartEnded {
        wait: Box::pin(async move {
            match ended {
                Some(mut ended) => drop(ended.wait_for(Option::is_some).await),
                None => std::future::pending().await,
            }
        }),
        _hold: hold,
    }
}

/// A wait on the part's end ([`part_ended`]), holding the part until it is dropped: past its
/// resolving, for as long as whoever heard the end keeps it.
struct PartEnded {
    wait: std::pin::Pin<Box<dyn Future<Output = ()> + Send>>,
    _hold: Option<Hold>,
}

impl Future for PartEnded {
    type Output = ();

    fn poll(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<()> {
        self.wait.as_mut().poll(cx)
    }
}

/// `runtime`, driven on the thread `name` until the part running now ends, and then shut down
/// without waiting: what the part spawned on it ends with the part.
///
/// # Errors
/// The thread could not start.
pub fn until_part_ends(
    name: &str,
    runtime: tokio::runtime::Runtime,
) -> std::io::Result<tokio::runtime::Handle> {
    let handle = runtime.handle().clone();
    let ended = part_ended();
    crate::spawn_thread(name, move || {
        runtime.block_on(ended);
        runtime.shutdown_background();
    })?;
    Ok(handle)
}

/// A value made once for each part, as a `OnceLock` makes one for the process: the runtime a
/// part's work runs on, made again for the next part once the last one's ended with it.
pub struct PartLocal<T>(Mutex<Option<(u64, T)>>);

impl<T: Clone> PartLocal<T> {
    #[must_use]
    pub const fn new() -> Self {
        Self(Mutex::new(None))
    }

    /// This part's value, made by `make` the first time the part asks.
    pub fn get_or_init(&self, make: impl FnOnce() -> T) -> T {
        let id = RUNNING
            .lock_recover()
            .as_ref()
            .map_or(0, |running| running.id);
        let mut kept = self.0.lock_recover();
        match &*kept {
            Some((made_for, value)) if *made_for == id => value.clone(),
            _ => {
                let value = make();
                *kept = Some((id, value.clone()));
                value
            }
        }
    }
}

impl<T: Clone> Default for PartLocal<T> {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One part runs in a process at a time, so these tests take turns.
    static ONE_PART: Mutex<()> = Mutex::new(());

    /// What a part spawned is dropped when it ends, and the part after it runs on a runtime of
    /// its own.
    #[test]
    fn a_part_ending_drops_what_it_spawned() {
        let _turn = ONE_PART.lock_recover();
        let part_runtime = Part::begin().unwrap();
        let shared = Arc::new(());
        let kept = Arc::clone(&shared);
        let ends = crate::app().spawn(part_ended());
        part().spawn(async move {
            std::future::pending::<()>().await;
            drop(kept);
        });
        let first = part().thread_id();
        part_runtime.end(Duration::from_secs(1));
        assert_eq!(
            Arc::strong_count(&shared),
            1,
            "the part's task still holds its value"
        );
        crate::app().block_on(ends).unwrap().unwrap();
        let next = Part::begin().unwrap();
        assert_ne!(part().thread_id(), first);
        drop(next);
        assert_eq!(part().thread_id(), crate::app().thread_id());
    }

    /// A thread that works for the part outside its runtime has let go of what it kept when the
    /// part's end returns, and finished its call into the part on a runtime that still ran.
    #[test]
    fn a_part_ending_waits_for_what_heard_it() {
        let _turn = ONE_PART.lock_recover();
        let running = Part::begin().unwrap();
        let shared = Arc::new(());
        let kept = Arc::clone(&shared);
        let mut ended = Box::pin(part_ended());
        let runtime = part().handle().clone();
        let worker = std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread()
                .build()
                .unwrap()
                .block_on(ended.as_mut());
            // The call it was making as the end came: a timer on the part's runtime.
            runtime.block_on(async { tokio::time::sleep(Duration::from_millis(1)).await });
            drop(kept);
            drop(ended);
        });
        running.end(Duration::from_secs(30));
        assert_eq!(
            Arc::strong_count(&shared),
            1,
            "the part's end returned while a thread working for it still kept its value"
        );
        worker
            .join()
            .expect("the thread's call into the part finished, not panicked");
    }
}
