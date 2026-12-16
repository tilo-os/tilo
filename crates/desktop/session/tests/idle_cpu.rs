//! A session at rest costs almost nothing.
//!
//! With the shell up on a workspace, no app open, nothing typed, nothing arriving and no
//! animation running, the session should be parked: what it costs is the CPU its threads run,
//! summed over the kernel's per-thread scheduler statistics, and at rest that is the odd turn of
//! a clock of its own — the tenth of a second a kept session is read at, the half minute a model
//! is looked for — and nothing else.
//!
//! A session that redraws without damage, that keeps asking a service, or that replays a move
//! nothing answered, burns a core for as long as it lasts. That is not a matter of the node it
//! runs on: work is what a session spends whether or not it gets a core to spend it on. This
//! starts the development session's own optimised build on a device with the seeded apps, waits
//! for it to come to rest, and sums what its threads run over a window with nothing changing.
//!
//! A session as it starts is another matter: its first seconds pay the shell's first frames, the
//! apps' records moving into the workspace and the services' first polls, which one measurement of
//! a freshly started session took for an idle burn (1.8 cores over a quarter of a second). The
//! reading as the session settles is printed beside the reading at rest, so the two are never
//! confused again.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::time::{Duration, Instant};

use crate::common::cost::{
    by_name, install_runtimes, install_seeded_apps, ms, start_showing_a_workspace, timed_session,
};
use crate::common::people::Person;

/// How long the session is given to come to rest once its workspace is up: the apps' records
/// kept in it, the services' first polls and the shell's first frames.
const REST_WITHIN: Duration = Duration::from_secs(30);
/// One reading of the settle: a window this long, summed.
const SAMPLE: Duration = Duration::from_millis(250);
/// What a session at rest may spend over [`SAMPLE`]: a twentieth of a core, which is one turn of
/// its tenth-of-a-second clock running a pass of a millisecond and nothing else.
const REST_BURN_MS: f64 = ms_of(SAMPLE) / 20.0;
/// How many quiet readings in a row the settle needs: a session still finishing its own work is
/// quiet for a moment and then is not, and a window taken in such a gap measures the work.
const QUIET_IN_A_ROW: usize = 3;
/// The window the assertion sums, with nothing typed, nothing arriving and nothing opening. Long
/// enough that the work a session does on a clock of its own — the tenth of a second it is read
/// at, the half minute a model is looked for — is many times over in it, and a burst is part of
/// the mean rather than the whole reading.
const WINDOW: Duration = Duration::from_secs(10);
/// What the session may spend over [`WINDOW`]: a tenth of a core. A session measured at rest over
/// ten seconds spends a hundredth of that (27 ms over two seconds, and the same rate over ten), so
/// the bound leaves a session's own clocks room for several times their cost; a session that
/// burns a core — one that replays a move nothing answered, or draws without damage — spends ten
/// times the bound, and one that never finishes starting spends the 1.8 cores the startup does.
const BOUND_MS: f64 = ms_of(WINDOW) / 10.0;

/// `window` in milliseconds, for the bounds above.
const fn ms_of(window: Duration) -> f64 {
    window.as_millis() as f64
}

/// What the threads of `pid` ran over `window`.
fn spent(pid: u32, window: Duration) -> (f64, Vec<(String, f64)>) {
    let before: Vec<(String, u64)> = by_name(pid)
        .into_iter()
        .map(|(name, cpu)| (name, cpu.ran_ns))
        .collect();
    let end = Instant::now() + window;
    while Instant::now() < end {
        std::thread::sleep(Duration::from_millis(5));
    }
    let mut rows: Vec<(String, f64)> = by_name(pid)
        .into_iter()
        .map(|(name, cpu)| {
            let earlier = before
                .iter()
                .find(|(was, _)| *was == name)
                .map_or(cpu.ran_ns, |(_, ran)| *ran);
            (name, ms(cpu.ran_ns.saturating_sub(earlier)))
        })
        .filter(|(_, ran)| *ran >= 0.1)
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    (rows.iter().map(|(_, ran)| *ran).sum(), rows)
}

/// What the session spent, by thread, as a failure and a passing run's log both read it.
fn reading(total: f64, rows: &[(String, f64)]) -> String {
    format!(
        "{total:.1} ms of CPU in {} threads: {}",
        rows.len(),
        rows.iter()
            .take(12)
            .map(|(name, ran)| format!("{name} {ran:.1}"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

#[test]
fn a_session_at_rest_costs_almost_no_cpu() {
    let _settled = ui::motion::testing::settled();
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    device.run_session(timed_session());
    install_seeded_apps(&mut device);
    let trusted = install_runtimes(&device);
    device.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    start_showing_a_workspace(&mut device);
    let pid = device
        .session_pid()
        .unwrap_or_else(|| panic!("{}'s session runs", device.label));
    // What the session spends as its own startup finishes, printed beside the reading at rest: a
    // session that keeps spending this a minute after its workspace showed is not settling, and
    // one that spends it only here is a session doing what it owes at its first look.
    let (starting, starting_rows) = spent(pid, SAMPLE);
    println!(
        "an idle session: {} as it settles",
        reading(starting, &starting_rows)
    );
    // The session comes to rest: its apps' records are in the workspace the shell shows, and no
    // window opens, no key is typed, nothing arrives. The settle reads the session's own threads
    // and its own reading of the move, and gives up asking after the deadline: a session that
    // never rests is what the assertion below is for.
    let deadline = Instant::now() + REST_WITHIN;
    let mut settled = false;
    let mut quiet = 0;
    while Instant::now() < deadline {
        let kept = device.state()["state"]["apps_kept_in_workspace"].as_bool() == Some(true);
        let (total, _) = spent(pid, SAMPLE);
        quiet = if kept && total <= REST_BURN_MS {
            quiet + 1
        } else {
            0
        };
        if quiet >= QUIET_IN_A_ROW {
            settled = true;
            break;
        }
    }
    let (total, rows) = spent(pid, WINDOW);
    println!(
        "an idle session: {total:.1} ms of CPU over {} ms in {} threads; settled {settled}",
        WINDOW.as_millis(),
        rows.len(),
    );
    let apps_in_workspace = device.state()["state"]["apps_in_workspace"]
        .as_str()
        .unwrap_or("unknown")
        .to_owned();
    let warnings = device.warnings();
    device.stop();
    assert!(
        total <= BOUND_MS,
        "a session at rest ran {total:.1} ms of CPU over {} ms of wall, where at most \
         {BOUND_MS:.0} ms is one session's rest (a tenth of a core):\n  {}\n\
         settled: {settled} (a session still at work {} ms after its workspace showed is not at \
         rest either); its apps' records: {}\nwhat it warned:\n{}",
        WINDOW.as_millis(),
        reading(total, &rows),
        REST_WITHIN.as_millis(),
        apps_in_workspace,
        warnings,
    );
}
