//! Work the broker's loop hands off, on a runtime that is not the loop's.
//!
//! The broker answers every app and shell on one thread. Work that may wait for a disk (an
//! admission's journal write, a workspace's sync) runs elsewhere, and so does everything that
//! work spawns: a blocking thread of the loop's own runtime would hand each task it spawns back
//! to the loop, which then waits for the disk itself. [`off_loop`] runs the work on the blocking
//! pool of a small runtime of its own, whose workers run what the work spawns.

use tilo_actions::remote::{ActionCallError, Pending};

/// How many workers run what handed-off work spawns.
#[cfg(not(target_arch = "wasm32"))]
const WORKERS: usize = 2;

/// The runtime handed-off work runs on, started with the first work handed off.
#[cfg(not(target_arch = "wasm32"))]
fn runtime() -> Result<&'static tokio::runtime::Runtime, String> {
    static RUNTIME: std::sync::OnceLock<Result<tokio::runtime::Runtime, String>> =
        std::sync::OnceLock::new();
    RUNTIME
        .get_or_init(|| {
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(WORKERS)
                .thread_name("tilo-handed-off")
                .enable_all()
                .build()
                .map_err(|error| format!("the runtime for work off the broker's loop: {error}"))
        })
        .as_ref()
        .map_err(Clone::clone)
}

/// `work`, which may wait for a disk, answered as a pending. Called on a runtime's thread (the
/// broker's loop, or a link's), it runs on the handed-off runtime's blocking pool, and what it
/// spawns runs on that runtime, so the caller's turn never stands behind the disk. A thread that
/// is no runtime's holds nothing else and runs it itself.
pub fn off_loop<T: Send + 'static>(
    work: impl FnOnce() -> Pending<Result<T, ActionCallError>> + Send + 'static,
) -> Pending<Result<T, ActionCallError>> {
    let (done, answer) = tilo_actions::remote::pending();
    let run = move || {
        work().then(move |answered| {
            // An answer that never came leaves this one abandoned, as the work's own was: the
            // caller that took its question back is told nothing.
            if let Some(answered) = answered {
                done.complete(answered);
            }
        });
    };
    if tokio::runtime::Handle::try_current().is_err() {
        run();
        return answer;
    }
    #[cfg(not(target_arch = "wasm32"))]
    match runtime() {
        Ok(runtime) => drop(runtime.spawn_blocking(run)),
        Err(reason) => return Pending::ready(Err(ActionCallError::Unavailable { reason })),
    }
    #[cfg(target_arch = "wasm32")]
    run();
    answer
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::off_loop;

    /// Handed off from a loop, work that spawns a task which waits for a disk leaves the loop
    /// free: the loop's next turn comes while the task still waits.
    #[test]
    fn what_handed_off_work_spawns_never_runs_on_the_loop() {
        let (disk, synced) = mpsc::channel::<()>();
        let (turned, turn) = mpsc::channel();
        let looping = std::thread::spawn(move || {
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            let caller = std::thread::current().id();
            runtime.block_on(async move {
                let answered = off_loop(move || {
                    let (done, answer) = tilo_actions::remote::pending();
                    drop(tokio::spawn(async move {
                        let ran_on = std::thread::current().id();
                        // The disk: it syncs once the test lets it, or gives up.
                        let _ = synced.recv_timeout(Duration::from_secs(20));
                        done.complete(Ok(ran_on));
                    }));
                    answer
                });
                // The loop's next turn.
                tokio::time::sleep(Duration::from_millis(10)).await;
                let _ = turned.send(());
                let ran_on = answered.await.unwrap().unwrap();
                assert_ne!(ran_on, caller, "the spawned task ran on the loop's thread");
            });
        });
        let turned = turn.recv_timeout(Duration::from_secs(10));
        drop(disk);
        assert!(
            turned.is_ok(),
            "the loop took its next turn while the handed-off work's task waited for the disk"
        );
        looping.join().unwrap();
    }
}
