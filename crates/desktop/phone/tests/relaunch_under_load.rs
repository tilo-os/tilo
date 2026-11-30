//! A phone that is killed and launched again is its person's at once, whatever else the computer
//! it runs on is doing: its window is handed the person's workspace, not the wait for one.
//!
//! The daemon reads its places from the process's environment, and a process hands its first
//! window one connection, so this binary is one test, as `relaunch.rs` is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

mod server;
mod support;

use std::time::{Duration, Instant};

/// How long a relaunch may take before it hands the window its connection: a start that waits on
/// a lock, a retry or the part that ended shows here. Opening the copies the part kept has its own
/// budget with the workspaces; this holds the launch to no more than a whole start. A debug build
/// under this load hands it over in about two seconds.
const UP_WITHIN: Duration = Duration::from_secs(3);

#[test]
fn a_phone_launched_again_starts_its_persons_part_at_once_under_load() {
    let (_home, server) = server::for_phone();
    let joined = server::joined(&server);
    joined.phone.stop().expect("the phone's daemon stops");

    // The computer is busy while the phone starts again, as a node running other tests' work is,
    // or a person's own programs beside their phone's.
    let load = Load::of_threads(2);
    let asked = Instant::now();
    tilo_phone::start().expect("the phone's device starts as its launch starts it");
    let took = asked.elapsed();
    drop(load);

    assert!(
        ui::launch::connection_handed(),
        "the phone's window is handed its connection to the person's workspace"
    );
    assert!(
        took < UP_WITHIN,
        "the phone's person's part took {took:?} to start again and hand the window its \
         connection, not under {UP_WITHIN:?}"
    );
    // The part started is the one that lists what this device keeps: the workspace it joined.
    let devices = tilo_phone::files()
        .and_then(|files| {
            files.ask(|device| device.devices().map_err(|error| format!("{error:#}")))
        })
        .and_then(|devices| devices)
        .expect("the phone's daemon answers what it keeps");
    assert!(
        devices
            .workspaces
            .iter()
            .any(|held| held.key == server.workspace),
        "the phone lists the workspace it keeps: {devices:?}"
    );
}

/// Threads that keep the machine working while the phone starts again: each writes and reads a
/// small file, as another test's store or a person's program does, without taking the cores the
/// phone's own start needs to make progress.
struct Load {
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Load {
    fn of_threads(count: usize) -> Self {
        let stop = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let threads = (0..count)
            .map(|_| {
                let stop = std::sync::Arc::clone(&stop);
                std::thread::spawn(move || {
                    let Ok(dir) = tempfile::tempdir() else {
                        return;
                    };
                    let path = dir.path().join("work");
                    let mut kept = 0_u64;
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        kept = kept.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                        let _ = std::fs::write(&path, kept.to_le_bytes());
                        let _ = std::fs::read(&path);
                        std::thread::sleep(Duration::from_millis(5));
                    }
                    std::hint::black_box(kept);
                })
            })
            .collect();
        Self { stop, threads }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}
