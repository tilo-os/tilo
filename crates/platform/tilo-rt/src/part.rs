//! The part of a process that serves one person: an app runtime of its own, ended with the part,
//! so nothing the part spawned keeps what it used once it ends.

use std::future::Future;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use tilo_lock::MutexRecover as _;
use tokio::sync::watch;

use crate::AppRuntime;

/// The part running now: its runtime, what says when it ends, and which part it is. The runtime is
/// kept for the process's life, so a borrow of it is as long as one of [`crate::app()`]: what it
/// keeps once its part ended is a handle to a runtime that is shut down, and nothing it ran.
struct Running {
    runtime: &'static AppRuntime,
    ended: watch::Receiver<Option<Duration>>,
    id: u64,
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
    driver: Option<std::thread::JoinHandle<()>>,
    id: u64,
}

impl Part {
    /// Begin a part: [`part()`] is its runtime until it ends.
    ///
    /// # Errors
    /// Its runtime's thread could not start.
    pub fn begin() -> std::io::Result<Self> {
        let (ending, ended) = watch::channel(None);
        let mut until = ended.clone();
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
        *RUNNING.lock_recover() = Some(Running { runtime, ended, id });
        Ok(Self {
            ending,
            driver: Some(driver),
            id,
        })
    }

    /// End the part: its tasks are dropped, waiting at most `within` for the blocking calls among
    /// them, and every runtime that ends with it ends.
    pub fn end(mut self, within: Duration) {
        self.finish(within);
    }

    fn finish(&mut self, within: Duration) {
        let runtime = {
            let mut running = RUNNING.lock_recover();
            // Only this part's own entry goes: a part that began after this one, if any, runs now.
            match running.as_ref() {
                Some(now) if now.id == self.id => running.take(),
                _ => None,
            }
        };
        self.ending.send_replace(Some(within));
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
pub fn part_ended() -> impl Future<Output = ()> + Send + 'static {
    let ended = RUNNING
        .lock_recover()
        .as_ref()
        .map(|running| running.ended.clone());
    async move {
        match ended {
            Some(mut ended) => drop(ended.wait_for(Option::is_some).await),
            None => std::future::pending().await,
        }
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
    use std::sync::Arc;

    /// What a part spawned is dropped when it ends, and the part after it runs on a runtime of
    /// its own.
    #[test]
    fn a_part_ending_drops_what_it_spawned() {
        let part_runtime = Part::begin().unwrap();
        let shared = Arc::new(());
        let kept = Arc::clone(&shared);
        let ends = part_ended();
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
        crate::app().block_on(ends).unwrap();
        let next = Part::begin().unwrap();
        assert_ne!(part().thread_id(), first);
        drop(next);
        assert_eq!(part().thread_id(), crate::app().thread_id());
    }
}
