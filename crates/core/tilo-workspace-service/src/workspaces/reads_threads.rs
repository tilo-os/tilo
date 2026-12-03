//! Threads of the service's own that carry the reads of a workspace's store that take its lock.
//!
//! What a store's index holds is read without its lock, on the thread that asks. Everything
//! else an app reads of a store (a record's content, its versions, a document's changes) takes
//! the store's lock, which a write holds while it commits. The thread that asks is often one every
//! app waits on, as the broker's that answers every app's commands: a read that waited there for
//! a write would stop every other app's command behind it. These threads wait instead, and
//! nothing else runs on them.
//!
//! The reads themselves run on the runtime's blocking threads ([`Reads::runtime`] is what a read
//! is spawned on); the reads an ask waits on are the runtime's own tasks, driven on one thread by
//! the same `block_on` that watches for the end. When the end is told — the holder drops, or the
//! part of the process ends — the thread tells the reads still running to stop before its runtime
//! shuts down: the tasks are cancelled where the driver still polls them, and the blocking reads
//! are waited for until they end. No read is polled on a driver that is shutting down, which a
//! timer of one takes as a panic, and no wait here ends on a time it made up: each ends because a
//! read finished or was cancelled.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError};

/// The reads of the threads' runtime: what a caller spawns a read on, and what the thread waits
/// for as it ends.
#[derive(Clone)]
pub(crate) struct Reads {
    runtime: tokio::runtime::Handle,
    carrying: Arc<Carrying>,
}

/// What the runtime is carrying: the reads still running, and the tasks the end cancels.
#[derive(Default)]
struct Carrying {
    /// Reads started and not yet ended, one spawned on the runtime and one on its blocking
    /// threads alike: the thread ends its runtime once none is left.
    left: Mutex<usize>,
    /// Told when a read ends, while the thread waits on its driver.
    ended: tokio::sync::Notify,
    /// Told when a read ends, while the thread waits off its driver.
    quiet: Condvar,
    /// The end was told: a read started after it runs where it was asked for instead.
    stopping: AtomicBool,
    /// The number a task is kept under until it ends, so the end can cancel it: only where a
    /// task is spawned on the runtime ([`Reads::spawn_read`], the build that serves apps).
    #[cfg(any(feature = "apps", test))]
    tokens: std::sync::atomic::AtomicU64,
    /// The tasks on the runtime, to cancel when the end is told.
    cancels: Mutex<HashMap<u64, tokio::task::AbortHandle>>,
    /// The threads' runtime is shut.
    finished: AtomicBool,
}

impl Carrying {
    /// The reads still running.
    fn running(&self) -> usize {
        *self.left.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The end was told.
    fn stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
    }

    /// Count one read in, under the lock `quiet` waits on, so the wait below cannot miss it.
    fn start(&self) {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        *left = left.saturating_add(1);
    }

    /// Count one read out: it ended, however it ended.
    fn end(&self, token: Option<u64>) {
        if let Some(token) = token {
            let _ = self
                .cancels
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&token);
        }
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        *left = left.saturating_sub(1);
        drop(left);
        self.quiet.notify_all();
        self.ended.notify_one();
    }

    /// Wait, off the driver, for the reads on the blocking threads to end. The service's own end
    /// closes what they wait on — a writer that ended with it, a channel whose sender dropped —
    /// so they end; the wait is not given a time it made up.
    fn wait_for_reads(&self) {
        let mut left = self.left.lock().unwrap_or_else(PoisonError::into_inner);
        while *left > 0 {
            left = self
                .quiet
                .wait(left)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(left);
    }
}

/// One read, running: it counts as carried until it ends, however it ends — an answer, a panic,
/// or the cancellation the end told it.
struct Running<'a> {
    carrying: &'a Carrying,
    token: Option<u64>,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.carrying.end(self.token);
    }
}

/// The threads reads are carried on, ended when dropped or when the part of the process they were
/// started for ends.
pub(crate) struct ReadsThreads {
    reads: Reads,
    /// Dropped with its holder, which ends the threads.
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl ReadsThreads {
    /// Start the thread driving the runtime reads are spawned on.
    pub(crate) fn start() -> std::io::Result<Self> {
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 8));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .thread_name("tilo-ws-reads")
            // Every app's reads the index does not answer run here: a read of a store a write
            // holds waits for it on the runtime's blocking threads, and none of them reads a
            // store of its own, so a waiting read never parks the read it waits for.
            .on_thread_start(super::waits_for_no_store)
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let carrying = Arc::new(Carrying::default());
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let ended = tilo_rt::part_ended();
        let ending = Arc::clone(&carrying);
        let winding = Arc::clone(&carrying);
        std::thread::Builder::new()
            .name("tilo-ws-reads".into())
            .spawn(move || {
                runtime.block_on(async {
                    tokio::select! {
                        _ = stopped => {}
                        () = ended => {}
                    }
                    // Tell the reads still running to stop, cancelling the runtime's own tasks
                    // here, where the driver still polls them: each drops its future, and with
                    // it what it waited on, on this thread.
                    ending.stopping.store(true, Ordering::SeqCst);
                    let cancels: Vec<tokio::task::AbortHandle> = {
                        let mut held = ending
                            .cancels
                            .lock()
                            .unwrap_or_else(PoisonError::into_inner);
                        held.drain().map(|(_, cancel)| cancel).collect()
                    };
                    for cancel in cancels {
                        cancel.abort();
                    }
                    // The driver goes on turning until the last task ended: its count falls as
                    // each cancelled future drops, on this thread.
                    loop {
                        let heard = ending.ended.notified();
                        tokio::pin!(heard);
                        heard.as_mut().enable();
                        if ending.running() == 0 {
                            break;
                        }
                        heard.await;
                    }
                });
                // The blocking reads end as the service does; what they wait on ends with it.
                winding.wait_for_reads();
                // Every read ended before its runtime shut, so no task and no timer of one is
                // left for the shutdown to drop.
                runtime.shutdown_background();
                {
                    let _left = winding.left.lock().unwrap_or_else(PoisonError::into_inner);
                    winding.finished.store(true, Ordering::SeqCst);
                }
                winding.ended.notify_waiters();
                winding.quiet.notify_all();
            })?;
        Ok(Self {
            reads: Reads {
                runtime: handle,
                carrying,
            },
            _stop: stop,
        })
    }

    /// The reads these threads carry.
    pub(crate) fn reads(&self) -> Reads {
        self.reads.clone()
    }
}

/// A read carried: spawned on the reads threads, or read where it was asked for because their
/// end was told first.
pub(crate) enum CarriedRead<T> {
    Spawned(tokio::task::JoinHandle<T>),
    Here(T),
}

impl Reads {
    /// The runtime the thread drives: what a read is spawned on.
    pub(crate) fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }

    /// `work`, a read an ask waits on, run on the runtime: counted while it runs, and cancelled
    /// when the end is told, so the thread waits for it as it ends rather than after its runtime
    /// shut. Handed back when the end was told first: nothing starts on a runtime that is ending.
    ///
    /// Only the build that serves apps runs an ask's answer on this runtime; the device's own
    /// service reads through [`Reads::carry`].
    #[cfg(any(feature = "apps", test))]
    pub(crate) fn spawn_read<F>(&self, work: F) -> Result<tokio::task::JoinHandle<F::Output>, F>
    where
        F: std::future::Future + Send + 'static,
        F::Output: Send + 'static,
    {
        if self.carrying.stopping() {
            return Err(work);
        }
        let token = self.carrying.tokens.fetch_add(1, Ordering::SeqCst);
        self.carrying.start();
        let carrying = Arc::clone(&self.carrying);
        let spawned = self.runtime.spawn(async move {
            let _running = Running {
                carrying: &carrying,
                token: Some(token),
            };
            work.await
        });
        self.carrying
            .cancels
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(token, spawned.abort_handle());
        // The end may have been told between the check above and this task: it is not in the
        // list the end cancelled, so it cancels itself, and the thread need not wait for it.
        if self.carrying.stopping() {
            spawned.abort();
        }
        Ok(spawned)
    }

    /// `read`, a read of a store that takes its lock, run on the blocking threads: counted so
    /// the thread ends only once it did, however it ends. Read where it was asked for when the
    /// end was told first, so a read never starts on a runtime that is ending.
    pub(crate) fn carry<T>(&self, read: impl FnOnce() -> T + Send + 'static) -> CarriedRead<T>
    where
        T: Send + 'static,
    {
        if self.carrying.stopping() {
            return CarriedRead::Here(read());
        }
        self.carrying.start();
        let carrying = Arc::clone(&self.carrying);
        CarriedRead::Spawned(self.runtime.spawn_blocking(move || {
            let _running = Running {
                carrying: &carrying,
                token: None,
            };
            read()
        }))
    }

    /// Whether the runtime is shut: nothing will run on it again.
    #[cfg(test)]
    fn finished(&self) -> bool {
        self.carrying.finished.load(Ordering::SeqCst)
    }

    /// Wait, with no time made up, for the runtime to be shut: the threads ended.
    #[cfg(test)]
    fn wait_finished(&self) {
        let mut left = self
            .carrying
            .left
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        while !self.finished() {
            left = self
                .carrying
                .quiet
                .wait(left)
                .unwrap_or_else(PoisonError::into_inner);
        }
        drop(left);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    /// Panics counted on the reads threads, and the hook that counts them installed once: the
    /// binary's other tests keep their own reporting, which the counting hook forwards to.
    static PANICS: AtomicUsize = AtomicUsize::new(0);
    static COUNTING: std::sync::Once = std::sync::Once::new();

    fn count_panics_on_reads_threads() {
        COUNTING.call_once(|| {
            let earlier = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |panic| {
                if std::thread::current().name() == Some("tilo-ws-reads") {
                    PANICS.fetch_add(1, Ordering::SeqCst);
                }
                earlier(panic);
            }));
        });
    }

    /// A watch waiting on a timer of its own is ended with the runtime, never polled on a driver
    /// that is shutting down: the read threads of a part that ends while a watch still waits on
    /// its next look take no panic.
    #[test]
    fn a_watch_waiting_on_a_timer_is_never_polled_while_its_runtime_ends() {
        count_panics_on_reads_threads();
        for round in 0..10 {
            let threads = super::ReadsThreads::start().expect("the reads threads start");
            let runtime = threads.reads().runtime();
            // A watch re-reading on its own clock: each tick is a timer the runtime drives,
            // and one of them lands as the part ends.
            runtime.spawn(async {
                loop {
                    let _ =
                        tokio::time::timeout(Duration::ZERO, std::future::pending::<()>()).await;
                    tokio::task::yield_now().await;
                }
            });
            std::thread::sleep(Duration::from_millis(10));
            drop(threads);
            std::thread::sleep(Duration::from_millis(20));
            assert_eq!(
                PANICS.load(Ordering::SeqCst),
                0,
                "round {round}: a reads thread polled a timer of a runtime that was shutting down"
            );
        }
    }

    /// A read an ask waits on, still running when the service stops, is cancelled before the
    /// runtime shuts down: the driver is still there to drop it, so no timer of it is polled on a
    /// shut driver, and the stop ends because the read was cancelled.
    #[test]
    fn a_service_stopping_with_a_read_in_flight_cancels_it_and_takes_no_panic() {
        count_panics_on_reads_threads();
        let threads = super::ReadsThreads::start().expect("the reads threads start");
        let reads = threads.reads();
        // A read waiting on its own clock: a timer the runtime drives, still out when the
        // service stops.
        assert!(
            reads
                .spawn_read(async {
                    tokio::time::sleep(Duration::from_secs(3600)).await;
                })
                .is_ok(),
            "a read starts on running threads"
        );
        std::thread::sleep(Duration::from_millis(20));
        let began = std::time::Instant::now();
        drop(threads);
        reads.wait_finished();
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "the stop waited {} s for a read it cancels",
            began.elapsed().as_secs_f32()
        );
        assert_eq!(
            PANICS.load(Ordering::SeqCst),
            0,
            "the reads thread polled a timer of a runtime that was shutting down"
        );
    }
}
