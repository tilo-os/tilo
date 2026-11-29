//! Where the phone's own start goes, from its first line to the shell's first frame.
//!
//! The steps are the start's own marks ([`tilo_startup_metrics`]): the launch begins them, the
//! device's daemon marks where it bound its endpoint and opened its profile, the person's part
//! where it opened their stores, the shell's read where its compiled packages were read, and the
//! window where it built the shell's view, laid it out and drew its first frame. The marks stay in
//! this process ([`tilo_startup_metrics::init_in_memory`]) and the shell's first frame says them
//! as one line, at a target the app's log keeps at `info` whatever else it drops, so the log of a
//! slow cold start says which step it spent its time in.
//!
//! On Android the process has loaded its libraries and been given the app's directories before
//! any of this runs: the first mark says how old the process was when it started the timeline, so
//! a reader sees that part too.

use std::sync::OnceLock;

/// The app the launch's line names, as a package id.
use crate::TILO_PHONE;

/// When this timeline began, once it has, with how old the process was then.
static BEGAN: OnceLock<Option<u64>> = OnceLock::new();

/// Start the launch's timeline, once for the process: the launch's first line calls it.
pub fn began() {
    BEGAN.get_or_init(|| {
        tilo_startup_metrics::init_in_memory();
        tilo_startup_metrics::mark("start");
        process_age_ms()
    });
}

/// How old this process was when [`began`] ran, where the kernel says: the library load and the
/// environment the app was given, which no mark of this process can cover.
#[must_use]
pub fn age_at_start_ms() -> Option<u64> {
    *BEGAN.get()?
}

/// The shell's first frame: say the launch's steps as one line, where the app's log keeps it.
pub fn shell_drew_first_frame() {
    let age = age_at_start_ms();
    if let Some(line) = tilo_startup_metrics::summary_line(TILO_PHONE) {
        tracing::info!(
            target: tilo_startup_metrics::LAUNCH_LATENCY_TARGET,
            process_age_ms = age.unwrap_or(0),
            "{line}"
        );
    }
}

/// How old this process is, in milliseconds, from the kernel's clock of its start: `None` where
/// the system does not say (anything but Linux, whose Android shares it).
#[must_use]
pub fn process_age_ms() -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        // `/proc/self/stat`'s command is parenthesised and may hold spaces: its fields are what
        // follows the last `)`, and `starttime` (the 22nd) is the nineteenth of those.
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        let start_ticks: u64 = stat
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse()
            .ok()?;
        let uptime = std::fs::read_to_string("/proc/uptime").ok()?;
        let uptime = uptime.split_whitespace().next()?;
        let (seconds, fraction) = uptime.split_once('.').unwrap_or((uptime, "0"));
        let seconds: u64 = seconds.parse().ok()?;
        let hundredths: u64 = fraction
            .chars()
            .chain(std::iter::repeat('0'))
            .take(2)
            .collect::<String>()
            .parse()
            .ok()?;
        // The same clock in hundredths of a second, which is all the age is said to.
        let now = seconds.checked_mul(100)?.checked_add(hundredths)?;
        // SAFETY: `sysconf` reads the system's constant, which takes no argument beyond its name.
        let hz = unsafe { libc::sysconf(libc::_SC_CLK_TCK) };
        let hz = u64::try_from(hz).ok().filter(|hz| *hz > 0)?;
        let started = start_ticks.checked_mul(100)?.checked_div(hz)?;
        now.checked_sub(started)?.checked_mul(10)
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        None
    }
}
