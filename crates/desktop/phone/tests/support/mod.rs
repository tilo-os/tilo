//! What a phone test stands on: the phone's home, laid out as Android lays out an app's files,
//! and the person's laptop, which prints the ticket the phone signs in with. A flow that has a
//! phone of the person's join their workspace reads these too.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports,
    reason = "test support: a failure here is the test's failure; each test uses part of it"
)]

use std::path::PathBuf;
use std::time::{Duration, Instant};

/// The phone's files: the directories Android hands the app (`getFilesDir()` and its cache), set
/// as the process's environment before the daemon starts, as the phone's launch sets them.
pub struct Home {
    home: tilo_test_env::AndroidHome,
}

impl Home {
    /// A home of its own for this process's phone.
    ///
    /// # Panics
    /// Called twice in one process: the daemon reads its places from the environment, once.
    pub fn new() -> Self {
        static MADE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        assert!(
            !MADE.swap(true, std::sync::atomic::Ordering::SeqCst),
            "one phone per test process"
        );
        // What the daemon says while the test drives it: the words a failure is read by, kept
        // with the test's own output.
        let _ = tracing_subscriber::fmt()
            .with_env_filter(
                tracing_subscriber::EnvFilter::try_from_default_env()
                    .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn")),
            )
            .with_test_writer()
            .try_init();
        let mut home = tilo_test_env::AndroidHome::new().expect("the phone's home");
        // Every daemon this test process starts binds a port of its own, read back from the
        // socket it bound, as a device behind a forward names one: test binaries running side
        // by side on one node never wait on the port a member's device takes its work on.
        home.env()
            .set(tilo_runtime::device::services::PORT_ENV, "0");
        Self { home }
    }

    /// Point the phone's daemon at `url`, the relay its server answers through: its endpoint
    /// picks that relay at once instead of looking for a public one nothing here serves.
    pub fn relay(&mut self, url: &str) {
        self.home.env().set("TILO_RELAY", url);
    }
}

/// The daemon's profile, where the phone keeps it.
pub fn profile() -> PathBuf {
    tilo_machine::account_daemon_profile().expect("a home for the daemon's profile")
}

/// Ask `read` until it answers `Ok`; what it answered last is the failure.
pub fn until<T>(what: &str, mut read: impl FnMut() -> Result<T, String>) -> T {
    let deadline = Instant::now()
        .checked_add(Duration::from_secs(60))
        .expect("a minute from now is on the clock");
    loop {
        match read() {
            Ok(value) => return value,
            Err(last) if Instant::now() > deadline => panic!("{what}: {last}"),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

/// What the phone's view shows first: its device, once the daemon answers what it reads. The
/// person asks the phone to sign in from there.
pub fn shown(phone: &tilo_runtime::in_process::Device) -> tilo_runtime::in_process::Devices {
    until("the phone's device answers what its view reads", || {
        phone.devices().map_err(|error| format!("{error:#}"))
    })
}

/// The person's laptop, serving one ticket: the workspace service's stand-in device, which the
/// phone's tests and the flow's share without reaching into the sync engine.
pub use tilo_runtime::device::issuing::test_support::Issuing;
