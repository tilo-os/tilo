//! Threads of the service's own that carry the reads of a workspace's store that take its lock.
//!
//! What a store's index holds is read without its lock, on the thread that asks. Everything
//! else an app reads of a store (a record's content, its versions, a document's changes) takes
//! the store's lock, which a write holds while it commits. The thread that asks is often one every
//! app waits on, as the broker's that answers every app's commands: a read that waited there for
//! a write would stop every other app's command behind it. These threads wait instead, and
//! nothing else runs on them.

/// The threads reads are carried on, ended when dropped or when the part of the process they were
/// started for ends.
pub(crate) struct ReadsThreads {
    runtime: tokio::runtime::Handle,
    /// Dropped with its holder, which ends the threads.
    _stop: tokio::sync::oneshot::Sender<()>,
}

/// How many reads wait for a store's lock at once: one per workspace a write holds, and one left
/// for the next.
const THREADS: usize = 2;

impl ReadsThreads {
    /// Start the threads, each driving the one runtime reads are spawned on.
    pub(crate) fn start() -> std::io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(THREADS)
            .thread_name("tilo-ws-reads")
            // Every app's reads the index does not answer run here, on two threads: a read of a
            // store a write holds waits for it on the runtime's blocking threads, leaving these
            // two to the reads of every other workspace and record.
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
                runtime.shutdown_background();
            })?;
        Ok(Self {
            runtime: handle,
            _stop: stop,
        })
    }

    /// The runtime the threads drive: what a read is spawned on.
    pub(crate) fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }
}
