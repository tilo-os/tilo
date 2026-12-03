//! A thread of the service's own that carries its writes.
//!
//! A write holds its workspace's lock while it waits (for the key service, for a link, for the
//! disk), and the thread that asked for it is often one that something else waits on: a broker's
//! loop answering a shell, or a runtime whose thread is sending to an app's process. Carrying the
//! write on a thread nothing else uses lets it finish whatever those threads wait for.

/// A thread of its own that carries writes, ended when it is dropped or the part of the process
/// it was started for ends: a write it runs may keep what asked for it.
pub(crate) struct WritesThread {
    runtime: tokio::runtime::Handle,
    /// Dropped with its holder, which ends the thread.
    _stop: tokio::sync::oneshot::Sender<()>,
}

impl WritesThread {
    /// Start a thread driving a runtime of its own: what every write it carries runs on, and
    /// nothing else does.
    pub(crate) fn start() -> std::io::Result<Self> {
        let workers = std::thread::available_parallelism().map_or(2, |n| n.get().clamp(2, 16));
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(workers)
            .thread_name("tilo-ws-writes")
            .enable_all()
            .build()?;
        let handle = runtime.handle().clone();
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let ended = tilo_rt::part_ended();
        std::thread::Builder::new()
            .name("tilo-ws-writes".into())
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

    /// The runtime the thread drives: what a write is spawned on.
    pub(crate) fn runtime(&self) -> tokio::runtime::Handle {
        self.runtime.clone()
    }
}
