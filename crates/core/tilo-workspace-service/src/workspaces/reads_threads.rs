//! Threads of the service's own that carry the reads of a workspace's store that take its lock.
//!
//! What a store's index holds is read without its lock, on the thread that asks. Everything
//! else an app reads of a store (a record's content, its versions, a document's changes) takes
//! the store's lock, which a write holds while it commits. The thread that asks is often one every
//! app waits on, as the broker's that answers every app's commands: a read that waited there for
//! a write would stop every other app's command behind it. These threads wait instead, and
//! nothing else runs on them.
//!
//! The reads themselves run on the runtime's blocking threads ([`Self::runtime`] is what a read
//! is spawned on); the runtime's own tasks are the watches a reader keeps, which only wait. They
//! are driven on one thread by the same `block_on` that watches for the end, so the end can
//! never catch one of them in a poll: a timer a waiting task holds is dropped inside the
//! runtime, never polled on a driver that is shutting down.

/// The threads reads are carried on, ended when dropped or when the part of the process they were
/// started for ends.
pub(crate) struct ReadsThreads {
    runtime: tokio::runtime::Handle,
    /// Dropped with its holder, which ends the threads.
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl ReadsThreads {
    /// Start the thread driving the runtime reads and watches are spawned on.
    pub(crate) fn start() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .thread_name("tilo-ws-reads")
            // Every app's reads the index does not answer run here: a read of a store a write
            // holds waits for it on the runtime's blocking threads, and none of them reads a
            // store of its own, so a waiting read never parks the read it waits for.
            .on_thread_start(super::waits_for_no_store)
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let ended = tilo_rt::part_ended();
        std::thread::Builder::new()
            .name("tilo-ws-reads".into())
            .spawn(move || {
                runtime.block_on(async {
                    tokio::select! {
                        _ = stopped => {}
                        () = ended => {}
                    }
                });
                // The tasks the runtime still holds are dropped by its shutdown, never polled:
                // a watch waiting on a timer of its own has no thread left to be polled on.
                runtime.shutdown_background();
            })?;
        Ok(Self {
            runtime: handle,
            _stop: stop,
        })
    }

    /// The runtime the thread drives: what a read is spawned on.
    pub(crate) fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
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
            let runtime = threads.runtime();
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
}
