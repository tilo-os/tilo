//! Bounded process-tree performance hints shared by native and compatibility game
//! launch paths.

#[cfg(target_os = "linux")]
const SCHED_FLAG_UTIL_CLAMP_MIN: u64 = 0x20;
#[cfg(target_os = "linux")]
const IOPRIO_WHO_PROCESS: libc::c_int = 1;
#[cfg(target_os = "linux")]
const IOPRIO_CLASS_SHIFT: libc::c_int = 13;
#[cfg(target_os = "linux")]
const IOPRIO_CLASS_BEST_EFFORT: libc::c_int = 2;
#[cfg(target_os = "linux")]
const IOPRIO_CLASS_IDLE: libc::c_int = 3;
/// 25% of the kernel's 0..=1024 utilization scale.
pub const GAME_UTIL_MIN: u32 = 256;
/// One microsecond.
pub const GAME_TIMER_SLACK_NS: libc::c_ulong = 1_000;
/// Priority 2 within the ordinary best-effort I/O class.
pub const GAME_IO_PRIORITY: libc::c_int = 2;

#[cfg(target_os = "linux")]
#[repr(C)]
struct SchedAttr {
    size: u32,
    policy: u32,
    flags: u64,
    nice: i32,
    priority: u32,
    runtime: u64,
    deadline: u64,
    period: u64,
    util_min: u32,
    util_max: u32,
}

/// Apply a best-effort utilization floor to the current process.
#[cfg(target_os = "linux")]
fn game_sched_attr() -> SchedAttr {
    SchedAttr {
        size: u32::try_from(std::mem::size_of::<SchedAttr>()).unwrap_or(0),
        policy: 0,
        flags: SCHED_FLAG_UTIL_CLAMP_MIN,
        nice: 0,
        priority: 0,
        runtime: 0,
        deadline: 0,
        period: 0,
        util_min: GAME_UTIL_MIN,
        // The kernel validates min <= max even though only the MIN flag is requested.
        util_max: 1024,
    }
}

#[cfg(target_os = "linux")]
fn apply_game_uclamp() -> libc::c_long {
    let mut attr = game_sched_attr();
    // Preserve the launcher/cgroup's existing policy, nice value, deadline parameters and utilization
    // ceiling.
    let result = unsafe {
        libc::syscall(
            libc::SYS_sched_getattr,
            0,
            &raw mut attr,
            std::mem::size_of::<SchedAttr>(),
            0,
        )
    };
    if result != 0 {
        return result;
    }
    attr.flags |= SCHED_FLAG_UTIL_CLAMP_MIN;
    attr.util_min = GAME_UTIL_MIN;
    attr.util_max = attr.util_max.max(GAME_UTIL_MIN);
    // SAFETY: `attr` has Linux's sched_attr C layout and remains live for the direct syscall.
    unsafe { libc::syscall(libc::SYS_sched_setattr, 0, &raw const attr, 0) }
}

#[cfg(target_os = "linux")]
fn apply_game_timer_slack() -> libc::c_int {
    // SAFETY: PR_SET_TIMERSLACK consumes one integer value and no pointers.
    unsafe { libc::prctl(libc::PR_SET_TIMERSLACK, GAME_TIMER_SLACK_NS, 0, 0, 0) }
}

#[cfg(target_os = "linux")]
fn game_ioprio() -> libc::c_int {
    (IOPRIO_CLASS_BEST_EFFORT << IOPRIO_CLASS_SHIFT) | GAME_IO_PRIORITY
}

#[cfg(target_os = "linux")]
fn apply_game_io_priority() -> libc::c_long {
    // SAFETY: ioprio_set consumes scalar values only.
    unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, game_ioprio()) }
}

/// The lowest priority within the ordinary best-effort I/O class: batch work that never starves.
pub const BACKGROUND_IO_PRIORITY: libc::c_int = 7;

/// Make this process and its children batch work the person never waits on: the lowest CPU
/// share (nice 19) and the lowest best-effort I/O priority, so everything they use comes first,
/// as a background slice's weights would give it. Only plain syscalls: callable between `fork`
/// and `exec`.
#[cfg(target_os = "linux")]
pub fn apply_background_hints() -> std::io::Result<()> {
    // SAFETY: setpriority and ioprio_set consume scalar values only.
    let niced = unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) };
    if niced != 0 {
        return Err(std::io::Error::last_os_error());
    }
    let ioprio = (IOPRIO_CLASS_BEST_EFFORT << IOPRIO_CLASS_SHIFT) | BACKGROUND_IO_PRIORITY;
    // SAFETY: as above.
    if unsafe { libc::syscall(libc::SYS_ioprio_set, IOPRIO_WHO_PROCESS, 0, ioprio) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Make the calling thread, and the threads it starts from now on, idle work: it runs only on a
/// core nothing else wants (`SCHED_IDLE`), and its reads and writes wait for every other's (the
/// idle I/O class). What a device does for later, such as compiling the apps it already holds
/// at its start, never takes a core from what the person or the device's own start waits on.
#[cfg(target_os = "linux")]
pub fn apply_idle_hints() -> std::io::Result<()> {
    // SCHED_IDLE takes no priority, and a `sched_param` carries padding glibc and musl lay out
    // differently (musl's is private): a zeroed struct says what both mean, every field zero,
    // without naming a field one of them does not have.
    // SAFETY: a sched_param is plain integers, for which zero is a value.
    let param: libc::sched_param = unsafe { std::mem::zeroed() };
    // SAFETY: `param` is a live sched_param; pid 0 names the calling thread.
    if unsafe { libc::sched_setscheduler(0, libc::SCHED_IDLE, &raw const param) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: ioprio_set consumes scalar values only.
    if unsafe {
        libc::syscall(
            libc::SYS_ioprio_set,
            IOPRIO_WHO_PROCESS,
            0,
            IOPRIO_CLASS_IDLE << IOPRIO_CLASS_SHIFT,
        )
    } != 0
    {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Apply the bounded game scheduling profile to this process and its children.
#[cfg(target_os = "linux")]
pub fn apply_game_performance_hints() -> std::io::Result<()> {
    if apply_game_uclamp() != 0 {
        let error = std::io::Error::last_os_error();
        // Permit launch on a non-Tilo kernel that lacks uclamp entirely.
        if error.raw_os_error() != Some(libc::EOPNOTSUPP) {
            return Err(error);
        }
    }
    if apply_game_timer_slack() != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if apply_game_io_priority() != 0 {
        let error = std::io::Error::last_os_error();
        if !matches!(error.raw_os_error(), Some(libc::ENOSYS | libc::EOPNOTSUPP)) {
            return Err(error);
        }
    }
    Ok(())
}

/// Non-Linux hosts retain their native scheduler policy.
#[cfg(not(target_os = "linux"))]
pub fn apply_game_performance_hints() -> std::io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_test_env::SpawnUnderEnvLock as _;

    const EXEC_PROBE_ENV: &str = "TILO_GAME_HINT_EXEC_PROBE";

    /// Idle work is the thread's that asked for it and the threads it starts, never the rest of
    /// the process.
    #[cfg(target_os = "linux")]
    #[test]
    fn idle_work_is_the_asking_threads_and_its_childrens_alone() {
        // SAFETY: pid 0 names the calling thread; the call reads no memory.
        let policy = || unsafe { libc::sched_getscheduler(0) };
        let before = policy();
        let (inside, started) = std::thread::spawn(move || {
            apply_idle_hints().unwrap();
            let started = std::thread::spawn(policy).join().unwrap();
            (policy(), started)
        })
        .join()
        .unwrap();
        assert_eq!(inside, libc::SCHED_IDLE);
        assert_eq!(
            started,
            libc::SCHED_IDLE,
            "a thread idle work starts is idle too"
        );
        assert_eq!(
            policy(),
            before,
            "the rest of the process keeps its priority"
        );
    }

    #[cfg(target_os = "linux")]
    fn current_uclamp_min() -> Option<u32> {
        let mut scheduler = game_sched_attr();
        // SAFETY: scheduler is a live writable sched_attr and the remaining scalar arguments request
        // attributes for the calling thread.
        let result = unsafe {
            libc::syscall(
                libc::SYS_sched_getattr,
                0,
                &raw mut scheduler,
                std::mem::size_of::<SchedAttr>(),
                0,
            )
        };
        (result == 0).then_some(scheduler.util_min)
    }

    #[cfg(target_os = "linux")]
    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "each phase keeps one former test's body verbatim"
    )]
    fn kernel_applies_scoped_game_hints_through_exec() {
        fn game_hints_survive_exec_into_the_final_process() {
            if std::env::var_os(EXEC_PROBE_ENV).is_some() {
                // This is the post-exec probe.
                let timer_slack = unsafe { libc::prctl(libc::PR_GET_TIMERSLACK, 0, 0, 0, 0) };
                assert_eq!(
                    i64::from(timer_slack),
                    i64::try_from(GAME_TIMER_SLACK_NS).unwrap()
                );

                // SAFETY: ioprio_get consumes scalar arguments only.
                let io_priority =
                    unsafe { libc::syscall(libc::SYS_ioprio_get, IOPRIO_WHO_PROCESS, 0) };
                if std::env::var_os("TILO_GAME_HINT_EXPECT_IOPRIO").is_some() {
                    assert_eq!(io_priority, libc::c_long::from(game_ioprio()));
                }
                if std::env::var_os("TILO_GAME_HINT_EXPECT_UCLAMP").is_some() {
                    assert_eq!(current_uclamp_min(), Some(GAME_UTIL_MIN));
                }
                return;
            }

            std::thread::spawn(|| {
                let uclamp_applied = apply_game_uclamp() == 0;
                assert_eq!(apply_game_timer_slack(), 0);
                let ioprio_applied = apply_game_io_priority() == 0;

                let executable = std::env::current_exe().expect("current test executable");
                let mut child = std::process::Command::new(executable);
                child
                    .arg("--exact")
                    .arg("performance::tests::kernel_applies_scoped_game_hints_through_exec")
                    .arg("--nocapture")
                    .env(EXEC_PROBE_ENV, "1");
                if uclamp_applied {
                    child.env("TILO_GAME_HINT_EXPECT_UCLAMP", "1");
                }
                if ioprio_applied {
                    child.env("TILO_GAME_HINT_EXPECT_IOPRIO", "1");
                }
                let output = child.output_locked().expect("execute game-hint probe");
                let stdout = String::from_utf8_lossy(&output.stdout);
                assert!(
                    output.status.success(),
                    "{stdout}\n{}",
                    String::from_utf8_lossy(&output.stderr)
                );
                // libtest exits 0 when `--exact` selects nothing; require the probe ran.
                assert!(
                    stdout.contains("test result: ok. 1 passed"),
                    "the post-exec probe ran no test: {stdout}"
                );
            })
            .join()
            .expect("game exec-inheritance test thread");
        }
        // Child role: the post-exec probe re-enters this test and must read the inherited kernel state
        // before any other phase runs.
        if std::env::var_os(EXEC_PROBE_ENV).is_some() {
            game_hints_survive_exec_into_the_final_process();
            return;
        }
        {
            std::thread::spawn(|| {
                let applied = apply_game_uclamp();
                let uclamp_error = (applied != 0).then(std::io::Error::last_os_error);
                assert_eq!(apply_game_timer_slack(), 0);
                if applied == 0 {
                    let mut scheduler = game_sched_attr();
                    // SAFETY: scheduler points to a live sched_attr-sized writable object; pid/flags
                    // zero request the calling thread.
                    let result = unsafe {
                        libc::syscall(
                            libc::SYS_sched_getattr,
                            0,
                            &raw mut scheduler,
                            std::mem::size_of::<SchedAttr>(),
                            0,
                        )
                    };
                    assert_eq!(result, 0);
                    assert_eq!(scheduler.util_min, GAME_UTIL_MIN);
                    // A boost, never a realtime policy: the thread stays SCHED_OTHER at priority 0.
                    assert_eq!(scheduler.policy, 0);
                    assert_eq!(scheduler.priority, 0);
                } else {
                    assert_eq!(
                        uclamp_error.and_then(|error| error.raw_os_error()),
                        Some(libc::EOPNOTSUPP),
                        "uclamp may be absent, but permission/ABI errors are regressions"
                    );
                }
                // SAFETY: PR_GET_TIMERSLACK takes no pointer arguments and returns the current calling
                // thread's value directly.
                let actual = unsafe { libc::prctl(libc::PR_GET_TIMERSLACK, 0, 0, 0, 0) };
                assert_eq!(actual, 1_000);
                let io_applied = apply_game_io_priority();
                let io_error = (io_applied != 0).then(std::io::Error::last_os_error);
                if io_applied == 0 {
                    // SAFETY: ioprio_get consumes scalar arguments and returns the packed
                    // class/priority for the current process.
                    let actual =
                        unsafe { libc::syscall(libc::SYS_ioprio_get, IOPRIO_WHO_PROCESS, 0) };
                    assert_eq!(actual, libc::c_long::from(game_ioprio()));
                } else {
                    assert!(matches!(
                        io_error.and_then(|error| error.raw_os_error()),
                        Some(libc::ENOSYS | libc::EOPNOTSUPP)
                    ));
                }
            })
            .join()
            .expect("game-hint test thread");
        }
        {
            std::thread::spawn(|| {
                apply_game_performance_hints().expect("Tilo game scheduling profile");
                // SAFETY: PR_GET_TIMERSLACK returns the calling thread's scalar value and consumes no
                // pointer arguments.
                let actual = unsafe { libc::prctl(libc::PR_GET_TIMERSLACK, 0, 0, 0, 0) };
                assert_eq!(actual, 1_000);
            })
            .join()
            .expect("game profile test thread");
        }
        {
            std::thread::spawn(|| {
                // SAFETY: setpriority consumes scalar arguments.
                assert_eq!(unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 7) }, 0);
                let before = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
                assert_eq!(before, 7);

                let applied = apply_game_uclamp();
                if applied == 0 {
                    let after = unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
                    assert_eq!(after, before);
                } else {
                    assert_eq!(
                        std::io::Error::last_os_error().raw_os_error(),
                        Some(libc::EOPNOTSUPP)
                    );
                }
            })
            .join()
            .expect("nice-preservation test thread");
        }
        // Phase `game_hints_survive_exec_into_the_final_process` (defined above).
        game_hints_survive_exec_into_the_final_process();
    }
}
