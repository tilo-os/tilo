//! Lightweight startup-timing capture, to measure the effect of shader precompile, glyph
//! atlas warmth and other cold-start work.
//!
//! [`mark`] records `Instant::now()` against the module's `origin` (process start). Events
//! are serialised to a JSON file at `TILO_STARTUP_METRICS_PATH` as they come, by a
//! background thread once [`start_writer`] ran, so marking never waits for the disk, and in
//! full at process exit or an explicit [`dump`]. Disabled, `mark` reads a single atomic
//! pointer and returns.
//!
//! Not `tracing` events and spans: those need the subscriber at the moment of the event,
//! and the compositor's runs mid-startup, while the work to measure happens before it.
//!
//! # Output shape
//!
//! ```json
//! {
//!   "origin_epoch_ms": 1783250000000,
//!   "origin_epoch_us": 1783250000000123,
//!   "launcher": [
//!     { "name": "launcher-start",     "epoch_us": 1783249999880000 },
//!     { "name": "sandbox-argv-ready", "epoch_us": 1783249999930000 },
//!     { "name": "sandbox-entered",    "epoch_us": 1783249999950000 },
//!     { "name": "sandbox-exec",       "epoch_us": 1783249999955000 }
//!   ],
//!   "events": [
//!     { "name": "main-start",           "ns": 0,         "cpu_ns": 1200000 },
//!     { "name": "compositor-run-start", "ns": 42100000,  "cpu_ns": 30500000 },
//!     { "name": "font-system-ready",    "ns": 118400000, "cpu_ns": 61000000 },
//!     { "name": "first-paint",          "ns": 305200000, "cpu_ns": 140800000 }
//!   ]
//! }
//! ```
//!
//! `origin_epoch_us` is `origin_epoch_ms` at microsecond precision. `launcher` covers the
//! time before `main`, which the process's own clock cannot see: the phase marks of the
//! `tilo-launcher` process that set up this app's sandbox, in Unix-epoch microseconds
//! ([`handoff_mark`], handed over in [`LAUNCHER_MARKS_ENV`]). The launcher's last own mark,
//! `sandbox-argv-ready`, is taken just before it spawns bubblewrap; the sandbox shim adds
//! `sandbox-entered` when it starts inside the sandbox and `sandbox-exec` just before it
//! executes the app ([`handoff_entry`]), so `origin_epoch_us` minus `sandbox-exec` is the
//! dynamic loader and library constructors.
//!
//! `cpu_ns` is the CPU every thread of the process had run by the mark (Linux only), so the
//! difference between two marks is the work done between them, which their wall time on a
//! machine that is busy with other work is not.

use serde::Serialize;
use std::sync::{Condvar, Mutex, OnceLock, PoisonError};
use tilo_lock::MutexRecover as _;
use web_time::Instant;

/// One launch's process and surface timing. Placement remains the compositor's; this
/// crate owns only the FIFO timing correlation, so launch diagnostics can be tested without
/// linking the full desktop.
#[derive(Clone, Debug)]
struct PendingLaunch {
    id: u64,
    key: String,
    requested_at: Instant,
    spawned_at: Option<Instant>,
    /// The instance the launch's window shows, when the launch named one: its window asks for it
    /// by its tag, which is what binds the window to this launch.
    instance: Option<u64>,
    /// Handed to the shell, which asks for the window again with its place: that ask is this
    /// launch, timed from the person's request ([`launch_handed_on`]).
    handed_on: bool,
    surface_id: Option<u64>,
    mapped_at: Option<Instant>,
    /// Where the compositor's dispatch got to before the spawn ([`launch_phase`]), and where
    /// the session's loop got to before the spawn and between the map and the first presented
    /// frame ([`launch_present_phase`]), in order.
    phases: Vec<(&'static str, Instant)>,
}

/// The most phases one launch keeps: every step of the session's loop over the few passes an
/// open takes, with room left for a slow one.
const LAUNCH_PHASES_MAX: usize = 512;

/// The most launches the table keeps. More than a person's desktop opens at
/// once, so a launch whose window never comes (an app that failed inside its
/// sandbox, a window that does not reach this display) is retired by the next
/// launch rather than kept for the session's life.
const PENDING_LAUNCHES_MAX: usize = 64;

static LAUNCHES: Mutex<Vec<PendingLaunch>> = Mutex::new(Vec::new());

/// How many mapped launches wait for their first presented frame. The
/// compositor reads this every frame it draws, so it is an atomic rather than
/// a look in the table.
static AWAITING_FIRST_PRESENT: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

/// Whether a launch was asked for and has started nothing yet: the session's loop marks its
/// steps for it ([`launch_present_phase`]) as it does for a window awaiting its first frame. Every
/// step of every pass reads this, so it is an atomic rather than a look in the table.
static DISPATCHING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Say in [`DISPATCHING`] whether `launches` holds one that has started nothing yet: called with
/// the table held, after each change to it.
fn note_dispatching(launches: &[PendingLaunch]) {
    DISPATCHING.store(
        launches.iter().any(|launch| launch.spawned_at.is_none()),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub const LAUNCH_LATENCY_TARGET: &str = "tilo::launch_latency";

/// The `tracing` target of the compositor's Xwayland bridge lines: a workspace's X display
/// bound, the bridge started for its first client, the scale it announced, its exit or idle
/// stop, each with how long it had been up. A handful of lines per X11 app session.
pub const XWAYLAND_TARGET: &str = "tilo::xwayland";

/// The `tracing` target of one-time repairs of a person's saved state: what each decided at
/// session start and why, a few lines per session. A repair that changes nothing must still
/// say why, in the log a device keeps.
pub const REPAIR_TARGET: &str = "tilo::repair";

/// The `tracing` target of where a person's input went: each input device the compositor
/// opened or lost, each finger contact's route as it begins, and each launchpad card that
/// activated. One line per device and per contact, so a key or tap that did nothing says in
/// the device's log where it went.
pub const INPUT_ROUTE_TARGET: &str = "tilo::input_route";

/// The `tracing` target of every step of joining a workspace, and of the certificate
/// renewals a join depends on: the directory read, the entry asked, the enrollment presented,
/// the host's answer, the workspace slot made and taken away, and each certificate due,
/// renewed or failed. A handful of lines per join, so a join that lands nowhere says where
/// it stopped.
pub const JOIN_FLOW_TARGET: &str = "tilo::join_flow";

/// The `tracing` target of what an app writes to its standard streams, each line prefixed
/// with the app it came from (`[app so.tilo.notes stderr] …`): the only account of a launch
/// that failed inside the app. Relayed at `info`, bounded by the launch that reads it, and
/// always kept whatever `RUST_LOG` says.
pub const APP_OUTPUT_TARGET: &str = "tilo::app_output";

/// The `tracing` target of what became of each app that is not Tilo's across an in-place
/// restart of the desktop: kept or ended as the desktop went, taken back or not (and why) as
/// the next one started, and shown in its saved tabs or as new windows. One line per app at
/// each step, so the log a device keeps says what a restart kept.
pub const KEPT_APPS_TARGET: &str = "tilo::kept_apps";
/// Each account password the session keeps in the workspace's vault, releases to an app, or
/// refuses to.
pub const ACCOUNT_PASSWORDS_TARGET: &str = "tilo::account_passwords";

/// Targets the session log keeps at `info` whatever the base filter: rare lines that time
/// an app's open, the compositor's and launcher's share of it before the app's own clock
/// starts, what the session's repairs decided, where touch went, every step of joining a
/// workspace, what an app itself said, what a restart kept of the apps, and each account
/// password kept, released or refused.
const ALWAYS_LOGGED: [&str; 8] = [
    LAUNCH_LATENCY_TARGET,
    XWAYLAND_TARGET,
    REPAIR_TARGET,
    INPUT_ROUTE_TARGET,
    JOIN_FLOW_TARGET,
    APP_OUTPUT_TARGET,
    KEPT_APPS_TARGET,
    ACCOUNT_PASSWORDS_TARGET,
];

/// The compositor's log filter directives for a `RUST_LOG` of `rust_log`: that filter
/// (errors only when unset, as `tracing_subscriber::fmt::init` has it), with the
/// launch-latency and Xwayland bridge lines always on. A filter that names one of those
/// targets keeps its choice for it.
#[must_use]
pub fn log_directives(rust_log: Option<&str>) -> String {
    let base = rust_log.map(str::trim).filter(|value| !value.is_empty());
    let mut directives = base.unwrap_or("error").to_owned();
    for target in ALWAYS_LOGGED {
        if !base.is_some_and(|value| value.contains(target)) {
            directives.push(',');
            directives.push_str(target);
            directives.push_str("=info");
        }
    }
    directives
}

/// The pending-launch table. A panic while holding it leaves plain data, so a
/// poisoned lock is recovered rather than disabling timing for the session.
fn launch_table() -> std::sync::MutexGuard<'static, Vec<PendingLaunch>> {
    LAUNCHES.lock_recover()
}
static NEXT_LAUNCH_ID: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

/// A diagnostic generation, fixed at this process's first launch observation. Together with
/// the emitting process id it distinguishes compositor restarts; correlation only, never
/// evidence of identity or launch authority.
#[must_use]
pub fn launch_generation() -> u128 {
    static GENERATION: OnceLock<u128> = OnceLock::new();
    *GENERATION.get_or_init(|| u128::from(tilo_clock::unix_now_ns()))
}

/// The shell's ask for the window of an open of `key` it placed: the oldest launch of `key` the
/// shell was handed ([`launch_handed_on`]), which keeps its id and the time the person asked. An
/// ask with no such launch (the shell opening a window of its own accord) is a launch of its own.
pub fn launch_continued(key: impl Into<String>) -> u64 {
    let key = key.into();
    {
        let mut launches = launch_table();
        if let Some(launch) = launches
            .iter_mut()
            .find(|launch| launch.key == key && launch.handed_on)
        {
            launch.handed_on = false;
            if launch.phases.len() < LAUNCH_PHASES_MAX {
                launch.phases.push(("shell", Instant::now()));
            }
            return launch.id;
        }
    }
    launch_requested(key)
}

/// The person's newest press on the system's own surfaces, and the steps of the session's loop
/// since: a launch asked within [`PRESS_FOLLOWED`] of it says how long the way from the press to
/// its request took, and where the loop spent it ([`launch_requested`]).
struct Press {
    at: Instant,
    phases: Vec<(&'static str, Instant)>,
}

/// How long after a press a launch is still taken for its answer.
const PRESS_FOLLOWED: std::time::Duration = std::time::Duration::from_secs(3);

static PRESS: Mutex<Option<Press>> = Mutex::new(None);

/// Whether a press is followed ([`PRESS`]): read at every step of every pass.
static PRESSING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The person pressed a key or a button on the system's own surfaces at `at` (when it changed at
/// the device): a launch it asks reports the way from it to the request.
pub fn pressed(at: Instant) {
    *PRESS.lock_recover() = Some(Press {
        at,
        phases: Vec::new(),
    });
    PRESSING.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// The loop reached `phase` at `now`, for the press followed; one older than [`PRESS_FOLLOWED`]
/// is let go.
fn press_phase(phase: &'static str, now: Instant) {
    if !PRESSING.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut press = PRESS.lock_recover();
    if let Some(held) = press
        .as_mut()
        .filter(|held| now.saturating_duration_since(held.at) <= PRESS_FOLLOWED)
    {
        if held.phases.len() < LAUNCH_PHASES_MAX {
            held.phases.push((phase, now));
        }
        return;
    }
    *press = None;
    drop(press);
    PRESSING.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// The press a launch requested at `now` answers, taken: how long ago it was, and the loop's
/// steps since, as [`format_launch_phases`] says them.
fn take_press(now: Instant) -> Option<(u128, String)> {
    let press = PRESS.lock_recover().take()?;
    PRESSING.store(false, std::sync::atomic::Ordering::Relaxed);
    let waited = now.checked_duration_since(press.at)?;
    (waited <= PRESS_FOLLOWED).then(|| {
        let phases = format_launch_phases(press.at, &press.phases, "requested", now);
        (waited.as_micros(), phases)
    })
}

/// Begin timing one user-requested launch; same-app launches are FIFO.
pub fn launch_requested(key: impl Into<String>) -> u64 {
    let key = key.into();
    let id = NEXT_LAUNCH_ID.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let retired = {
        let mut launches = launch_table();
        let retired = (launches.len() >= PENDING_LAUNCHES_MAX).then(|| launches.remove(0));
        launches.push(PendingLaunch {
            id,
            key: key.clone(),
            requested_at: Instant::now(),
            spawned_at: None,
            instance: None,
            handed_on: false,
            surface_id: None,
            mapped_at: None,
            phases: Vec::new(),
        });
        note_dispatching(&launches);
        drop(launches);
        retired
    };
    if let Some(retired) = retired {
        retire(
            &retired,
            "application launch timing retired for a newer launch",
        );
    }
    if let Some((press_to_request_us, press_phases)) = take_press(Instant::now()) {
        tracing::info!(
            target: LAUNCH_LATENCY_TARGET,
            launch_id = id,
            launch_generation = launch_generation(),
            package_id = %key,
            press_to_request_us,
            press_phases,
            "application launch requested"
        );
    } else {
        tracing::info!(
            target: LAUNCH_LATENCY_TARGET,
            launch_id = id,
            launch_generation = launch_generation(),
            package_id = %key,
            "application launch requested"
        );
    }
    id
}

/// Note that the dispatch of the oldest unspawned launch of `key` reached `phase` now.
/// [`launch_spawned`] reports the phases with the spawn, so the compositor's share of an
/// open is split where it is spent. A launch nobody requested is not timed.
pub fn launch_phase(key: &str, phase: &'static str) {
    let mut launches = launch_table();
    if let Some(launch) = launches
        .iter_mut()
        .find(|launch| launch.key == key && launch.spawned_at.is_none())
        && launch.phases.len() < LAUNCH_PHASES_MAX
    {
        launch.phases.push((phase, Instant::now()));
    }
}

/// Note that the session's loop reached `phase` now, for every launch that has started nothing
/// yet and every one whose window is mapped and whose first frame is not presented yet:
/// [`launch_spawned`] and [`launch_first_present`] report them, so the time an open waits on the
/// loop (for it to take up the daemon's decision, or to draw the frame that shows the window) is
/// split where the loop spends it.
pub fn launch_present_phase(phase: &'static str) {
    if AWAITING_FIRST_PRESENT.load(std::sync::atomic::Ordering::Relaxed) == 0
        && !DISPATCHING.load(std::sync::atomic::Ordering::Relaxed)
        && !PRESSING.load(std::sync::atomic::Ordering::Relaxed)
    {
        return;
    }
    let now = Instant::now();
    press_phase(phase, now);
    for launch in launch_table()
        .iter_mut()
        .filter(|launch| launch.mapped_at.is_some() || launch.spawned_at.is_none())
    {
        if launch.phases.len() < LAUNCH_PHASES_MAX {
            launch.phases.push((phase, now));
        }
    }
}

/// `phase:ms,...`: each phase's interval, ending at that phase and starting at
/// the one before (`from` for the first), then `last`, the rest of the way to
/// `to`. Milliseconds to 0.1; a phase that took less than that is left out, its
/// time too little to say.
fn format_launch_phases(
    from: Instant,
    phases: &[(&'static str, Instant)],
    last: &'static str,
    to: Instant,
) -> String {
    let mut previous = from;
    let mut out = Vec::with_capacity(phases.len().saturating_add(1));
    for (name, at) in phases.iter().copied().chain(std::iter::once((last, to))) {
        let tenths = at.saturating_duration_since(previous).as_micros() / 100;
        if tenths > 0 || name == last {
            out.push(format!("{name}:{}.{}", tenths / 10, tenths % 10));
        }
        previous = previous.max(at);
    }
    out.join(",")
}

pub fn launch_spawned(id: u64, pid: u32) {
    let mut launches = launch_table();
    let Some(launch) = launches
        .iter_mut()
        .find(|launch| launch.id == id && launch.spawned_at.is_none())
    else {
        return;
    };
    let now = Instant::now();
    launch.spawned_at = Some(now);
    let (key, requested_at) = (launch.key.clone(), launch.requested_at);
    let phases = std::mem::take(&mut launch.phases);
    note_dispatching(&launches);
    // Log after releasing the table: a subscriber must never extend the
    // critical section every launch path contends on.
    drop(launches);
    tracing::info!(
        target: LAUNCH_LATENCY_TARGET,
        launch_id = id,
        launch_generation = launch_generation(),
        package_id = %key,
        pid,
        request_to_spawn_us = now.duration_since(requested_at).as_micros(),
        dispatch_phases = %format_launch_phases(requested_at, &phases, "registered", now),
        "application launcher spawned"
    );
}

/// The shell was handed launch `id` to place its window: its ask for the window, a
/// [`launch_requested`] of the same app, continues this launch rather than starting another.
pub fn launch_handed_on(id: u64) {
    if let Some(launch) = launch_table().iter_mut().find(|launch| launch.id == id) {
        launch.handed_on = true;
    }
}

/// The window of launch `id` shows `instance`, and asks for it by its tag ([`launch_mapped`]).
pub fn launch_shows(id: u64, instance: u64) {
    if let Some(launch) = launch_table().iter_mut().find(|launch| launch.id == id) {
        launch.instance = Some(instance);
    }
}

/// Bind the launch a window of `key` that just mapped belongs to, to the exact surface: the one
/// whose instance the window's `tag` names, or else the oldest launch of `key` that started a
/// process and named no instance. A launch that started nothing, or one waiting for another
/// instance's window, is never credited with this one.
pub fn launch_mapped(key: &str, surface_id: u64, tag: Option<&str>) {
    let instance = tag.and_then(|tag| tag.parse::<u64>().ok());
    let mut launches = launch_table();
    let unmapped = |launch: &&mut PendingLaunch| launch.key == key && launch.surface_id.is_none();
    let found = match instance {
        Some(instance)
            if launches
                .iter()
                .any(|launch| launch.instance == Some(instance)) =>
        {
            launches
                .iter_mut()
                .filter(unmapped)
                .find(|launch| launch.instance == Some(instance))
        }
        _ => launches
            .iter_mut()
            .filter(unmapped)
            .find(|launch| launch.spawned_at.is_some() && launch.instance.is_none()),
    };
    let Some(launch) = found else {
        return;
    };
    let now = Instant::now();
    launch.surface_id = Some(surface_id);
    launch.mapped_at = Some(now);
    launch.phases.clear();
    AWAITING_FIRST_PRESENT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let (id, key, requested_at, spawned_at) = (
        launch.id,
        launch.key.clone(),
        launch.requested_at,
        launch.spawned_at,
    );
    drop(launches);
    tracing::info!(
        target: LAUNCH_LATENCY_TARGET,
        launch_id = id,
        launch_generation = launch_generation(),
        package_id = %key,
        surface_id,
        request_to_map_us = now.duration_since(requested_at).as_micros(),
        spawn_to_map_us = spawned_at.map(|spawned| now.duration_since(spawned).as_micros()),
        mapped_epoch_us = tilo_clock::unix_now_ns() / 1_000,
        "application toplevel mapped"
    );
}

pub fn launch_first_present(surface_id: u64, frame_seq: u64) {
    if frame_seq == 0 {
        return;
    }
    let retired = {
        let mut launches = launch_table();
        let Some(index) = launches
            .iter()
            .position(|launch| launch.surface_id == Some(surface_id))
        else {
            return;
        };
        let retired = launches.remove(index);
        note_dispatching(&launches);
        drop(launches);
        retired
    };
    AWAITING_FIRST_PRESENT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    let Some(mapped_at) = retired.mapped_at else {
        return;
    };
    let now = Instant::now();
    tracing::info!(
        target: LAUNCH_LATENCY_TARGET,
        launch_id = retired.id,
        launch_generation = launch_generation(),
        package_id = %retired.key,
        surface_id,
        frame_seq,
        request_to_first_present_us = now.duration_since(retired.requested_at).as_micros(),
        spawn_to_first_present_us = retired.spawned_at.map(|spawned| now.duration_since(spawned).as_micros()),
        map_to_first_present_us = now.duration_since(mapped_at).as_micros(),
        present_phases = %format_launch_phases(mapped_at, &retired.phases, "presented", now),
        presented_epoch_us = tilo_clock::unix_now_ns() / 1_000,
        "application first frame presented"
    );
}

/// The app whose window this process draws on a desktop that is not Tilo's, where no compositor
/// of ours says when its first frame was presented: the process says it itself
/// ([`own_first_present`]).
static PRESENTS_ITSELF: OnceLock<(String, Instant)> = OnceLock::new();

/// This process's window is `app`'s, on a desktop whose compositor measures no launch: its first
/// presented frame is said by the process ([`own_first_present`]), timed from now.
pub fn presents_itself(app: &str) {
    let _ = PRESENTS_ITSELF.set((app.to_owned(), Instant::now()));
}

/// The first frame of this process's window was presented: said, as a Tilo compositor says it of
/// the windows it shows, by a process that [`presents_itself`]; and always by a launch the device
/// measures, which is what reads the line back.
pub fn own_first_present() {
    // The device that started this launch named it and asked for its timing: the line carries
    // the name, and the device reads it from what this process says on its error output.
    if let Some(launch) = measured_launch() {
        tracing::info!(
            target: LAUNCH_LATENCY_TARGET,
            launch_id = %launch,
            "application first frame presented"
        );
    }
    let Some((app, bound)) = PRESENTS_ITSELF.get() else {
        return;
    };
    tracing::info!(
        target: LAUNCH_LATENCY_TARGET,
        package_id = %app,
        bind_to_first_present_us = bound.elapsed().as_micros(),
        "application first frame presented"
    );
}

/// The launch this process is, as the device's daemon named it (`TILO_LAUNCH_ID`) when it asked
/// for its timing: what its first frame is reported by.
fn measured_launch() -> Option<&'static String> {
    static LAUNCH: OnceLock<Option<String>> = OnceLock::new();
    LAUNCH
        .get_or_init(|| {
            std::env::var("TILO_LAUNCH_ID")
                .ok()
                .filter(|launch| !launch.is_empty() && launch.len() <= 200)
        })
        .as_ref()
}

pub fn launch_window_closed(surface_id: u64) {
    let retired = {
        let mut launches = launch_table();
        let Some(index) = launches
            .iter()
            .position(|launch| launch.surface_id == Some(surface_id))
        else {
            return;
        };
        let retired = launches.remove(index);
        note_dispatching(&launches);
        drop(launches);
        retired
    };
    retire(&retired, "application window closed before its first frame");
}

#[must_use]
pub fn launches_awaiting_first_present() -> Vec<u64> {
    if AWAITING_FIRST_PRESENT.load(std::sync::atomic::Ordering::Relaxed) == 0 {
        return Vec::new();
    }
    launch_table()
        .iter()
        .filter_map(|launch| launch.surface_id)
        .collect()
}

/// Whether a launch's window has yet to be mapped: asked for, and no buffer it drew has reached
/// the compositor. While one is on its way, its process, that frame and the session's own drawing
/// allocate the whole way to the frame the window maps on.
#[must_use]
pub fn launch_awaiting_its_window() -> bool {
    launch_table()
        .iter()
        .any(|launch| launch.surface_id.is_none())
}

/// Log one launch's retirement, and stop counting its surface as awaiting.
fn retire(launch: &PendingLaunch, message: &'static str) {
    if launch.surface_id.is_some() {
        AWAITING_FIRST_PRESENT.fetch_sub(1, std::sync::atomic::Ordering::Relaxed);
    }
    tracing::info!(
        target: LAUNCH_LATENCY_TARGET,
        launch_id = launch.id,
        launch_generation = launch_generation(),
        package_id = %launch.key,
        spawned = launch.spawned_at.is_some(),
        mapped = launch.mapped_at.is_some(),
        request_to_retire_us = Instant::now().duration_since(launch.requested_at).as_micros(),
        "{message}"
    );
}

/// Retire one launch's timing, recording which startup phases it reached. Retirement can
/// also be placement cleanup: it does not prove a process failed.
pub fn launch_failed(id: u64) {
    let retired = {
        let mut launches = launch_table();
        let Some(index) = launches.iter().position(|launch| launch.id == id) else {
            return;
        };
        let retired = launches.remove(index);
        note_dispatching(&launches);
        drop(launches);
        retired
    };
    retire(
        &retired,
        "application launch timing retired before first frame",
    );
}

/// Global capture state: the first `mark` reads a single atomic pointer.
static METRICS: OnceLock<Option<Metrics>> = OnceLock::new();

struct Metrics {
    origin: Instant,
    origin_epoch_ms: u128,
    origin_epoch_us: u128,
    launcher: Vec<HandoffEvent>,
    events: Mutex<Vec<Event>>,
    /// Where the marks are written; `None` for a process that keeps them only to read them back
    /// itself ([`init_in_memory`]).
    output_path: Option<std::path::PathBuf>,
    /// Serialises writes and remembers both event count and observation, so a
    /// changed observation checkpoints even when no new event was appended.
    file: Mutex<Option<(usize, Option<NativeAdmissionSnapshot>)>>,
    native_admission: Mutex<Option<NativeAdmissionSnapshot>>,
    /// The background writer, once [`start_writer`] ran; `None` when its thread
    /// could not start.
    writer: OnceLock<Option<&'static Writer>>,
}

/// Content-free native admission, reported before application actions exist. RPC counters
/// cover this transport lifetime, not a claim about every route.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NativeAdmissionSnapshot {
    pub process_id: u32,
    pub continuity_instance: Option<u64>,
    #[serde(flatten)]
    pub connection: NativeAdmissionConnection,
    pub live_document_owners: usize,
    pub installed_document_owners: usize,
    #[serde(flatten)]
    pub history: NativeAdmissionHistory,
    #[serde(flatten)]
    pub directory: NativeAdmissionDirectory,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NativeAdmissionConnection {
    pub manager_connected: bool,
    pub ownership_reconciled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NativeAdmissionHistory {
    pub primary_history_ready: bool,
    pub all_owner_histories_ready: bool,
    pub action_history_ready: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NativeAdmissionDirectory {
    pub directory_enqueued: bool,
    pub transport_directory_rpc_successes: Option<u64>,
    pub transport_directory_rpc_failures: Option<u64>,
}

/// Replace the latest content-free observation, without appending startup events.
pub fn checkpoint_native_admission(snapshot: NativeAdmissionSnapshot) {
    if let Some(Some(metrics)) = METRICS.get() {
        metrics.checkpoint_admission(snapshot);
    }
}

/// Wakes the background writer: set when events arrived that it has not
/// written yet.
#[derive(Default)]
struct Writer {
    pending: Mutex<bool>,
    wake: Condvar,
}

/// How long the background writer gathers marks after writing before it writes again: a
/// burst of marks costs one write per interval, not one each.
const WRITE_SPACING: std::time::Duration = std::time::Duration::from_millis(50);

impl Metrics {
    /// Start capturing into `output_path` now. `launcher_marks` is the value of
    /// [`LAUNCHER_MARKS_ENV`], when the process that started this one set it.
    fn start(output_path: Option<std::path::PathBuf>, launcher_marks: Option<&str>) -> Self {
        let origin = Instant::now();
        let origin_epoch_us = u128::from(tilo_clock::unix_now_ns()) / 1_000;
        Self {
            origin,
            origin_epoch_ms: origin_epoch_us / 1_000,
            origin_epoch_us,
            launcher: launcher_marks.map(parse_handoff).unwrap_or_default(),
            events: Mutex::new(Vec::with_capacity(16)),
            output_path,
            file: Mutex::new(None),
            native_admission: Mutex::new(None),
            writer: OnceLock::new(),
        }
    }

    /// Replace the file with every event so far, unless it already holds
    /// them. Atomic: a reader sees the previous file or this one, whole.
    fn write_snapshot(&self) {
        let Some(output_path) = &self.output_path else {
            return;
        };
        let mut on_disk = self.file.lock_recover();
        let events = self.events.lock_recover().clone();
        let admission = self.native_admission.lock_recover().clone();
        let revision = (events.len(), admission.clone());
        if on_disk.as_ref() == Some(&revision) {
            return;
        }
        let mut payload = self.payload(&events);
        if let (Some(admission), Some(object)) = (admission, payload.as_object_mut()) {
            object.insert("native_admission".into(), serde_json::json!(admission));
        }
        if tilo_files::native::atomic::write_regenerable(
            output_path,
            &serde_json::to_vec_pretty(&payload).unwrap_or_default(),
        )
        .is_ok()
        {
            *on_disk = Some(revision);
        }
    }

    fn checkpoint_admission(&self, snapshot: NativeAdmissionSnapshot) {
        {
            let mut admission = self.native_admission.lock_recover();
            if admission.as_ref() == Some(&snapshot) {
                return;
            }
            *admission = Some(snapshot);
        }
        if !self.wake_writer() {
            self.write_snapshot();
        }
    }

    /// Have the background writer write soon; `false` when there is none, and
    /// the caller writes itself.
    fn wake_writer(&self) -> bool {
        let Some(Some(writer)) = self.writer.get() else {
            return false;
        };
        *writer.pending.lock_recover() = true;
        writer.wake.notify_one();
        true
    }

    fn payload(&self, events: &[Event]) -> serde_json::Value {
        serde_json::json!({
            "origin_epoch_ms": self.origin_epoch_ms,
            "origin_epoch_us": self.origin_epoch_us,
            "launcher": self.launcher,
            "events": events,
        })
    }
}

/// The background writer's loop: write whenever marks arrived, then gather the next ones
/// for [`WRITE_SPACING`].
fn write_marks(metrics: &'static Metrics, writer: &'static Writer) -> ! {
    loop {
        let mut pending = writer.pending.lock_recover();
        while !*pending {
            pending = writer
                .wake
                .wait(pending)
                .unwrap_or_else(PoisonError::into_inner);
        }
        *pending = false;
        drop(pending);
        metrics.write_snapshot();
        std::thread::sleep(WRITE_SPACING);
    }
}

#[derive(Serialize, Clone)]
struct Event {
    name: String,
    ns: u128,
    /// The CPU every thread of the process had run by the mark, where the system says: the
    /// work of a step, which a step's wall time on a busy machine is not.
    #[serde(skip_serializing_if = "Option::is_none")]
    cpu_ns: Option<u128>,
}

/// The CPU time every thread of this process has run so far.
fn process_cpu_ns() -> Option<u128> {
    #[cfg(target_os = "linux")]
    {
        let ran = rustix::time::clock_gettime(rustix::time::ClockId::ProcessCPUTime);
        let seconds = u64::try_from(ran.tv_sec).ok()?;
        let nanos = u32::try_from(ran.tv_nsec).ok()?;
        Some(std::time::Duration::new(seconds, nanos).as_nanos())
    }
    #[cfg(not(target_os = "linux"))]
    None
}

/// The variable `tilo-launcher` sets in the sandbox it starts, holding its own phase marks
/// for the app's startup file: `name@epoch_us` entries joined by `,`.
pub const LAUNCHER_MARKS_ENV: &str = "TILO_STARTUP_LAUNCHER_MARKS";

/// Set to `1` in a session's environment to measure the launches it starts: each app is told where
/// to write its startup timeline (`TILO_STARTUP_METRICS_PATH`) and logs its `APP-STARTUP` summary.
/// The one switch a measured session (the session's tests, the VM checks) turns on; without it an
/// app keeps no timeline.
pub const STARTUP_TIMELINE_ENV: &str = "TILO_STARTUP_TIMELINE";

/// Whether this session measures the launches it starts ([`STARTUP_TIMELINE_ENV`]).
#[must_use]
pub fn session_measures_launches() -> bool {
    std::env::var_os(STARTUP_TIMELINE_ENV).as_deref() == Some(std::ffi::OsStr::new("1"))
}

const HANDOFF_MAX_MARKS: usize = 32;
const HANDOFF_MAX_NAME: usize = 48;

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
struct HandoffEvent {
    name: String,
    epoch_us: u128,
}

fn handoff_name_ok(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= HANDOFF_MAX_NAME
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The marks in a [`LAUNCHER_MARKS_ENV`] value. Malformed entries are dropped: these are
/// diagnostics, never a reason to fail or alter a launch.
fn parse_handoff(value: &str) -> Vec<HandoffEvent> {
    value
        .split(',')
        .filter_map(|entry| {
            let (name, epoch_us) = entry.split_once('@')?;
            let epoch_us = epoch_us.parse().ok()?;
            handoff_name_ok(name).then(|| HandoffEvent {
                name: name.to_owned(),
                epoch_us,
            })
        })
        .take(HANDOFF_MAX_MARKS)
        .collect()
}

fn encode_handoff(marks: &[HandoffEvent]) -> String {
    marks
        .iter()
        .map(|mark| format!("{}@{}", mark.name, mark.epoch_us))
        .collect::<Vec<_>>()
        .join(",")
}

/// Marks of a process that starts the measured one. `None` when the shell did
/// not ask for startup metrics.
static HANDOFF: OnceLock<Option<Mutex<Vec<HandoffEvent>>>> = OnceLock::new();

/// Record `name` now in a process that launches an app (`tilo-launcher`); the
/// marks reach the app through [`handoff_env_value`] and land in its startup
/// file. A no-op unless `TILO_STARTUP_METRICS_PATH` is set, as the shell sets
/// it for every app it launches.
pub fn handoff_mark(name: &'static str) {
    let enabled = HANDOFF.get_or_init(|| {
        std::env::var_os("TILO_STARTUP_METRICS_PATH").map(|_| Mutex::new(Vec::new()))
    });
    let Some(marks) = enabled else { return };
    if !handoff_name_ok(name) {
        return;
    }
    let epoch_us = u128::from(tilo_clock::unix_now_ns()) / 1_000;
    let mut marks = marks.lock_recover();
    if marks.len() < HANDOFF_MAX_MARKS {
        marks.push(HandoffEvent {
            name: name.to_owned(),
            epoch_us,
        });
    }
}

/// The [`LAUNCHER_MARKS_ENV`] value holding every [`handoff_mark`] so far;
/// `None` when there is none.
#[must_use]
pub fn handoff_env_value() -> Option<String> {
    let marks = HANDOFF.get()?.as_ref()?;
    let marks = marks.lock_recover();
    (!marks.is_empty()).then(|| encode_handoff(&marks))
}

/// One [`LAUNCHER_MARKS_ENV`] entry for `name` at now, for a process between
/// the launcher and the app (the sandbox shim) to append to the value it
/// passes on. `None` for a name the app would drop.
#[must_use]
pub fn handoff_entry(name: &str) -> Option<String> {
    handoff_name_ok(name).then(|| {
        let epoch_us = u128::from(tilo_clock::unix_now_ns()) / 1_000;
        format!("{name}@{epoch_us}")
    })
}

static STARTUP_OPEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// [`mark`], only until the first frame is presented ([`close_startup`]): for code that
/// also runs on every later rebuild, which must not rewrite the startup file each time.
#[inline]
pub fn startup_mark(name: &str) {
    if STARTUP_OPEN.load(std::sync::atomic::Ordering::Relaxed) {
        mark(name);
    }
}

pub fn close_startup() {
    STARTUP_OPEN.store(false, std::sync::atomic::Ordering::Relaxed);
}

/// Finish measuring process startup when its first window presents. Later
/// windows have their own first frames, but the process only starts once.
pub fn first_present_summary(app: &str) -> Option<String> {
    if !STARTUP_OPEN.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return None;
    }
    mark("first-frame-presented");
    own_first_present();
    dump();
    summary_line(app)
}

/// Enable capture; idempotent. Reads `TILO_STARTUP_METRICS_PATH`: unset leaves the module
/// disabled, set means the file is written as marks come (see [`mark`]), on [`dump`] and at
/// process exit through a [`ScopedDumper`]. Run it at the earliest point in `main`, so
/// `origin` is a meaningful process start.
pub fn init() {
    METRICS.get_or_init(|| {
        let path = std::env::var_os("TILO_STARTUP_METRICS_PATH")?;
        let launcher = std::env::var(LAUNCHER_MARKS_ENV).ok();
        Some(Metrics::start(Some(path.into()), launcher.as_deref()))
    });
}

/// Enable capture with nothing written: a process that reads its own marks back
/// ([`take_marks_since`]) to say where a step of its own went, on its log. Idempotent, and a no-op
/// once [`init`] ran.
pub fn init_in_memory() {
    METRICS.get_or_init(|| Some(Metrics::start(None, None)));
}

static LAUNCHED_APP: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Name the app this process launches: the launch knows it (a `LaunchSpec` carries it), where a
/// process the platform starts itself has neither the launcher's `TILO_PACKAGE_ID` nor an
/// executable named after the app. The first name stands; a process launches one app.
pub fn name_launched_app(app: &str) {
    let _ = LAUNCHED_APP.set(app.to_owned());
}

/// The app [`name_launched_app`] named, [`summary_line`]'s name where the caller has no better.
#[must_use]
pub fn launched_app() -> Option<&'static str> {
    LAUNCHED_APP.get().map(String::as_str)
}

/// Take every mark made so far, and answer those named with `prefix` made at or after
/// `since_epoch_us`, each with when it was made, in microseconds since the Unix epoch, oldest
/// first: a process that reads its marks back for each step it says keeps none past it. Empty
/// unless capture is in memory ([`init_in_memory`]).
#[must_use]
pub fn take_marks_since(since_epoch_us: u64, prefix: &str) -> Vec<(String, u64)> {
    // A process whose marks go to a file keeps them for it.
    let Some(Some(m)) = METRICS
        .get()
        .filter(|m| m.as_ref().is_some_and(|m| m.output_path.is_none()))
    else {
        return Vec::new();
    };
    std::mem::take(&mut *m.events.lock_recover())
        .into_iter()
        .filter(|event| event.name.starts_with(prefix))
        .filter_map(|event| {
            let epoch_us = u64::try_from(m.origin_epoch_us.checked_add(event.ns / 1_000)?).ok()?;
            (epoch_us >= since_epoch_us).then_some((event.name, epoch_us))
        })
        .collect()
}

/// Record `name` at "now"; cheap when capture is disabled.
///
/// The file is replaced with every mark so far, since startup failures often end in a forced
/// reboot and an exit-only dump is least useful exactly then. Once [`start_writer`] ran a
/// background thread does that, at most once per `WRITE_SPACING`; before, the marking thread
/// writes.
#[inline]
pub fn mark(name: &str) {
    if let Some(Some(m)) = METRICS.get() {
        m.record(name);
    }
}

/// Write marks from a background thread from now on (see [`mark`]). Call it once the process
/// may have threads. Idempotent; where no thread can start, marks go on being written by the
/// thread that marks.
pub fn start_writer() {
    if let Some(Some(m)) = METRICS.get() {
        m.start_writer();
    }
}

impl Metrics {
    fn record(&self, name: &str) {
        let ns = self.origin.elapsed().as_nanos();
        self.events.lock_recover().push(Event {
            name: name.to_owned(),
            ns,
            cpu_ns: process_cpu_ns(),
        });
        if !self.wake_writer() {
            self.write_snapshot();
        }
    }

    fn start_writer(&'static self) {
        self.writer.get_or_init(|| {
            // One per process, for the life of the process.
            let writer: &'static Writer = Box::leak(Box::default());
            std::thread::Builder::new()
                .name("tilo-startup-marks".into())
                .spawn(move || write_marks(self, writer))
                .ok()
                .map(|_| writer)
        });
        // Marks made before the thread existed reach the file now, not with the next one.
        self.wake_writer();
    }
}

/// Serialise every recorded event to the configured file, now, on this thread. Called at
/// process exit through [`ScopedDumper`]; the explicit version lets tests dump before drop.
pub fn dump() {
    let Some(Some(m)) = METRICS.get() else { return };
    m.write_snapshot();
}

/// One line describing this process's startup so far, for a log reader:
/// `APP-STARTUP app=<app> total_ms=<ms> phases=until-<mark>:<ms>,... on_cpu=until-<mark>:<ms>,...`.
/// `total_ms` is the time to the latest mark. Each phase is the wall time from the previous mark
/// until the one it names, so it holds whatever ran before that mark, not the step the mark is
/// named after; phases under a millisecond are left out. `on_cpu` is the CPU the process ran in
/// the same gaps, where the system says: a phase much longer than its CPU waited (for a core, a
/// lock, a reply) rather than worked. `None` while capture is disabled.
pub fn summary_line(app: &str) -> Option<String> {
    let Some(Some(m)) = METRICS.get() else {
        return None;
    };
    let events = m
        .events
        .lock_recover()
        .iter()
        .map(|event| (event.name.clone(), event.ns, event.cpu_ns))
        .collect::<Vec<_>>();
    Some(format_summary(app, &events))
}

/// What the process holds now and the most it has held, as a log line:
/// `FIRST-FRAME-MEMORY rss_kib=<kib> peak_kib=<kib>`. `None` where the
/// system does not say (only Linux's `/proc/self/status` is read).
pub fn memory_line() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let status = std::fs::read_to_string("/proc/self/status").ok()?;
        let kib = |field: &str| {
            status
                .lines()
                .find_map(|line| line.strip_prefix(field))
                .and_then(|value| {
                    value
                        .trim()
                        .trim_end_matches("kB")
                        .trim()
                        .parse::<u64>()
                        .ok()
                })
                .unwrap_or(0)
        };
        Some(format!(
            "FIRST-FRAME-MEMORY rss_kib={} peak_kib={}",
            kib("VmRSS:"),
            kib("VmHWM:")
        ))
    }
    #[cfg(not(target_os = "linux"))]
    None
}

pub fn events() -> Vec<(String, u128)> {
    let Some(Some(m)) = METRICS.get() else {
        return Vec::new();
    };
    m.events
        .lock_recover()
        .iter()
        .map(|event| (event.name.clone(), event.ns))
        .collect()
}

fn format_summary(app: &str, events: &[(String, u128, Option<u128>)]) -> String {
    const MS: u128 = 1_000_000;
    let mut previous = 0u128;
    let mut previous_cpu = Some(0u128);
    let mut phases = Vec::new();
    let mut on_cpu = Vec::new();
    for (name, ns, cpu_ns) in events {
        let elapsed = ns.saturating_sub(previous);
        previous = previous.max(*ns);
        let ran = previous_cpu
            .zip(*cpu_ns)
            .map(|(from, to)| to.saturating_sub(from));
        previous_cpu = cpu_ns.map(|cpu| previous_cpu.map_or(cpu, |from| from.max(cpu)));
        if elapsed >= MS {
            phases.push(format!("until-{name}:{}", elapsed / MS));
            if let Some(ran) = ran {
                on_cpu.push(format!("until-{name}:{}", ran / MS));
            }
        }
    }
    let on_cpu = if on_cpu.is_empty() {
        String::new()
    } else {
        format!(" on_cpu={}", on_cpu.join(","))
    };
    format!(
        "APP-STARTUP app={app} total_ms={} phases={}{on_cpu}",
        previous / MS,
        phases.join(",")
    )
}

/// Dumps recorded events when it goes out of scope; instantiate at the top of `main` after
/// [`init`].
pub struct ScopedDumper;

impl Drop for ScopedDumper {
    fn drop(&mut self) {
        dump();
    }
}

/// Measure a closure and record the elapsed under `name`: useful for wrapping a known-slow
/// phase without threading marks around it. Records two events, `<name>` at entry and
/// `<name>-end` at exit.
pub fn span<T>(name: &str, f: impl FnOnce() -> T) -> T {
    mark(name);
    let out = f();
    let end_name = format!("{name}-end");
    mark(&end_name);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A startup whose window process waited for a core: the summary names each gap by the mark
    /// it ran until, and says how little of a long gap the process spent on the CPU.
    #[test]
    fn a_gap_is_named_until_its_mark_and_says_what_ran_on_the_cpu() {
        const MS: u128 = 1_000_000;
        let events = [
            ("app-prepare-end".to_owned(), 554 * MS, Some(6 * MS)),
            ("history-install".to_owned(), 759 * MS, Some(7 * MS)),
            ("first-frame".to_owned(), 759 * MS + 1, Some(7 * MS + 1)),
        ];
        assert_eq!(
            format_summary("so.tilo.maps", &events),
            "APP-STARTUP app=so.tilo.maps total_ms=759 \
             phases=until-app-prepare-end:554,until-history-install:205 \
             on_cpu=until-app-prepare-end:6,until-history-install:1"
        );
        // Where the system keeps no CPU time, the line says only the wall time.
        let wall_only = [("first-frame".to_owned(), 30 * MS, None)];
        assert_eq!(
            format_summary("so.tilo.maps", &wall_only),
            "APP-STARTUP app=so.tilo.maps total_ms=30 phases=until-first-frame:30"
        );
    }

    /// The pending launch `id`, as the table holds it: what it started, and the window credited
    /// to it.
    fn pending(id: u64) -> Option<(bool, Option<u64>)> {
        launch_table()
            .iter()
            .find(|launch| launch.id == id)
            .map(|launch| (launch.spawned_at.is_some(), launch.surface_id))
    }

    /// Two opens of one app, each handed to the shell to place and asked for again with its
    /// instance, whose windows map in the other order: each open is one launch, timed from the
    /// person's request, and each window is credited to the open whose instance it shows.
    #[test]
    fn an_open_the_shell_places_is_one_launch_credited_with_its_own_window() {
        let app = "so.tilo.test.launch-attribution";
        let first = launch_requested(app);
        launch_handed_on(first);
        let second = launch_requested(app);
        launch_handed_on(second);
        assert_ne!(first, second, "two opens are two launches");

        // The shell asks for each window again, in order: each ask continues its open.
        assert_eq!(
            launch_continued(app),
            first,
            "the shell's ask is the first open"
        );
        launch_shows(first, 41);
        launch_spawned(first, 7001);
        assert_eq!(
            launch_continued(app),
            second,
            "the shell's ask is the second open"
        );
        launch_shows(second, 42);
        launch_spawned(second, 7002);

        // The second open's window maps first.
        launch_mapped(app, 902, Some("42"));
        launch_mapped(app, 901, Some("41"));
        assert_eq!(
            pending(first),
            Some((true, Some(901))),
            "the first open's own window"
        );
        assert_eq!(
            pending(second),
            Some((true, Some(902))),
            "the second open's own window"
        );

        // A launch that started nothing is credited with no window.
        let idle = launch_requested(app);
        launch_mapped(app, 903, None);
        assert_eq!(
            pending(idle),
            Some((false, None)),
            "nothing started, nothing shown"
        );
        for id in [first, second, idle] {
            launch_failed(id);
        }
    }

    #[test]
    fn launch_latency_lines_survive_the_default_session_filter() {
        for unset in [None, Some("  ")] {
            let directives = log_directives(unset);
            assert!(directives.starts_with("error"), "{directives}");
            for target in ALWAYS_LOGGED {
                assert!(
                    directives.contains(&format!("{target}=info")),
                    "{target} is not logged under the default filter: {directives}"
                );
            }
        }

        // A filter a person set is kept, and a target they named keeps their choice.
        let warned = log_directives(Some("warn"));
        assert!(warned.starts_with("warn,"), "{warned}");
        let named = log_directives(Some("info,tilo::launch_latency=off"));
        assert!(
            named.starts_with("info,tilo::launch_latency=off,"),
            "{named}"
        );
        assert_eq!(named.matches("tilo::launch_latency").count(), 1, "{named}");
    }

    tilo_test_env::scenario! {
        fn launcher_marks_precede_the_apps_own_origin;

        phase launcher_marks_cross_into_the_app_file_and_reject_garbage;
        {
            let marks = [
                HandoffEvent {
                    name: "launcher-start".into(),
                    epoch_us: 1_783_250_000_000_000,
                },
                HandoffEvent {
                    name: "sandbox-argv-ready".into(),
                    epoch_us: 1_783_250_000_070_000,
                },
            ];
            let value = encode_handoff(&marks);
            assert_eq!(
                value,
                "launcher-start@1783250000000000,sandbox-argv-ready@1783250000070000"
            );
            assert_eq!(parse_handoff(&value), marks);
            // An app must never be able to smuggle structure into its own file.
            let parsed = parse_handoff("ok@1,Upper@2,bad name@3,no-time@,quote\"@4,,@5,x@-1,y@7");
            let names: Vec<_> = parsed.iter().map(|mark| mark.name.as_str()).collect();
            assert_eq!(names, ["ok", "y"]);
            let many = (0..100)
                .map(|i| format!("m@{i}"))
                .collect::<Vec<_>>()
                .join(",");
            assert_eq!(parse_handoff(&many).len(), HANDOFF_MAX_MARKS);

            // Starting capture writes nothing yet; the path is never touched.
            let metrics = Metrics::start(Some(std::env::temp_dir().join("unused.json")), Some(&value));
            let payload = metrics.payload(&[]);
            assert_eq!(payload["launcher"][1]["name"], "sandbox-argv-ready");
            assert_eq!(
                payload["launcher"][1]["epoch_us"].as_u64(),
                Some(1_783_250_000_070_000)
            );
            let origin_us = payload["origin_epoch_us"].as_u64().unwrap();
            assert_eq!(
                payload["origin_epoch_ms"].as_u64().unwrap(),
                origin_us / 1_000
            );
        }

        phase exec_origin_precedes_init;
        // The shim's exec mark, appended to the launcher's value, precedes the
        // app's own origin, so origin minus it is the loader's time.
        {
            let launcher = encode_handoff(&[HandoffEvent {
                name: "sandbox-argv-ready".into(),
                epoch_us: 1,
            }]);
            let value = format!("{launcher},{}", handoff_entry("sandbox-exec").unwrap());
            let metrics = Metrics::start(Some(std::env::temp_dir().join("unused.json")), Some(&value));
            let exec = metrics.launcher.last().unwrap();
            assert_eq!(exec.name, "sandbox-exec");
            assert!(exec.epoch_us <= metrics.origin_epoch_us);
            assert_eq!(handoff_entry("Not A Mark"), None);
        }
    }

    fn marks_in(path: &std::path::Path) -> Vec<String> {
        let Ok(bytes) = std::fs::read(path) else {
            return Vec::new();
        };
        let doc: serde_json::Value = serde_json::from_slice(&bytes).expect("a whole JSON file");
        doc["events"]
            .as_array()
            .expect("events")
            .iter()
            .map(|event| event["name"].as_str().expect("name").to_owned())
            .collect()
    }

    tilo_test_env::scenario! {
        fn a_metrics_file_is_written_as_marks_and_checkpoints_come;

        phase marks_reach_the_file_through_the_writer_thread;
        // Before the writer runs, the marking thread writes each mark; once it
        // runs, marks reach the file with no dump and no write on the marking
        // thread's account; a dump holds every mark; a write with nothing new
        // leaves the file alone.
        {
            let directory = std::env::temp_dir().join(format!(
                "tilo-startup-metrics-writer-{}-{}",
                std::process::id(),
                tilo_clock::unix_now_ns()
            ));
            std::fs::create_dir_all(&directory).unwrap();
            let path = directory.join("startup.json");
            let metrics: &'static Metrics = Box::leak(Box::new(Metrics::start(Some(path.clone()), None)));

            metrics.record("main-start");
            assert_eq!(
                marks_in(&path),
                ["main-start"],
                "written by the marking thread"
            );

            metrics.start_writer();
            assert!(metrics.writer.get().is_some_and(Option::is_some));
            metrics.record("first-window");
            metrics.record("first-frame");
            tilo_test_env::wait_until("the writer thread to write", || marks_in(&path).len() >= 3);
            assert_eq!(
                marks_in(&path),
                ["main-start", "first-window", "first-frame"]
            );

            // Nothing new: the file is not rewritten.
            std::fs::write(&path, br#"{"events":[{"name":"untouched"}]}"#).unwrap();
            metrics.write_snapshot();
            assert_eq!(marks_in(&path), ["untouched"]);
            // Something new: the whole history, in order.
            metrics.events.lock().unwrap().push(Event {
                name: "exit".into(),
                ns: 1,
                cpu_ns: None,
            });
            metrics.write_snapshot();
            assert_eq!(
                marks_in(&path),
                ["main-start", "first-window", "first-frame", "exit"]
            );
            let _ = std::fs::remove_dir_all(&directory);
        }
    }
}
