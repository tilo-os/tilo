//! A thread's or a process's own CPU time: what a measurement costs the machine, without the
//! waits a shared machine makes it take.

use std::time::Duration;

/// The CPU time this thread has used so far, user and kernel together.
///
/// A test that compares the cost of a step at two sizes measures the work the step does, not how
/// long a busy build node kept the thread off a core. The work is measured on the thread that
/// runs it: a test whose steps run on a runtime of many threads measures a thread's CPU only
/// where its future runs on that thread.
#[must_use]
pub fn thread_cpu_time() -> Duration {
    time(libc::CLOCK_THREAD_CPUTIME_ID)
}

/// The CPU time every thread of this process has used so far, user and kernel together: the
/// work of a step that hands parts of itself to other threads, as a write does to the threads
/// that keep it. Work another step leaves running in the background is counted where it runs.
#[must_use]
pub fn process_cpu_time() -> Duration {
    time(libc::CLOCK_PROCESS_CPUTIME_ID)
}

fn time(clock: libc::clockid_t) -> Duration {
    let mut at = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: the clock id and the struct are this process's own; the call only fills the struct.
    unsafe { libc::clock_gettime(clock, &raw mut at) };
    Duration::new(
        u64::try_from(at.tv_sec).unwrap_or_default(),
        u32::try_from(at.tv_nsec).unwrap_or_default(),
    )
}
