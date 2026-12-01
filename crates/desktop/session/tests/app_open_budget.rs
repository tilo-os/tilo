//! Every installed app opens within the splash budget its own manifest declares.
//!
//! An app's manifest promises, in `[entrypoint] splash-budget` (ms), how long a person waits
//! between asking for a window and its first view. This test opens each app the session's tests
//! can install from the programs their run built, and holds each open to the budget in the
//! manifest the package was installed with, read from the device's own store rather than from a
//! number written here.
//!
//! What it holds to the budget is the work of the open, not the time it took: the CPU the session
//! and the open's own processes (the launcher, the sandbox, the app, and for a tilolang app its
//! host and window) ran from the window asked for to the app's first presented frame, read from
//! the kernel's scheduler statistics for each of their threads. A test job shares its node, so the
//! wall clock of an open mostly measures how long its threads waited for a core; the time they
//! waited, and the wall time, are reported beside the work for whoever reads a failure. The
//! session, the apps, the launcher and the tilolang runtime are optimised builds, as they are on
//! a person's machine (t.toml's `session-host` and `app-open-tilolang`).
//!
//! Each app opens twice: once on an idle machine and once while one busy thread per core
//! saturates the job, so an app whose open does more work under contention (a spin, a retry, a
//! timeout that fires) is caught. Both are held to the same budget.
//!
//! The failure names each app over budget with its work, its waits and the phases the session and
//! the app spent them in, so its owner can say where the time went.
//!
//! The seeded tilolang apps are here beside them: each is an installed package the session opens
//! through the tilolang host it starts, whose instance the host runs and whose window the tilolang
//! runtime draws. Their budgets are the `splash_budget` their `app` headers declare, which
//! `tilolang build` writes as their manifest's `splash-budget`; an app that declares none fails
//! this test rather than passing at the manifest's default, since a shipped app owes a person the
//! promise. The host and the window are optimised builds too, and a test carries the signed
//! runtime bundles they name as a device does.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::significant_drop_tightening,
    reason = "test fixtures: a failed step is the assertion, and the session \
              outlives every call made into it"
)]

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use tilo_app_package::manifest::Manifest;

use crate::common::people::{Device, Person};

/// The installed apps this test opens: the apps of other packages that the run builds for
/// `tilo-session` (t.toml's `starts`) and whose harness installs a real package and starts it in
/// a session.
const APPS: [&str; 1] = ["so.tilo.passwords"];

/// The seeded tilolang apps this test opens, by package id: the apps of `apps/tl` a device
/// carries in place of the Rust apps they replaced, each an installed package of its own. An app
/// stands after the apps it uses (Calendar uses Settings and Mail), as a store installs nothing
/// whose imports it does not hold.
const TL_APPS: [&str; 7] = [
    "so.tilo.settings",
    "so.tilo.mail",
    "so.tilo.calendar",
    "so.tilo.notes",
    "so.tilo.tasks",
    "so.tilo.chat",
    "so.tilo.tube",
];

/// How an app is installed and opened: a Rust app's own package opens a process of its own, and a
/// tilolang app's opens through the tilolang host the session starts for it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Native,
    Tl,
}

/// Where the session asks for an app's window, as a person opening it from their applications
/// does.
fn install(device: &Device, app: &str) {
    match app {
        "so.tilo.passwords" => device.install_passwords(),
        other => panic!("no install for {other}, which this test names in APPS"),
    }
}

/// The store `device`'s image ships its apps in, as `/usr/share/tilo-apps` is a device's.
fn system_store(device: &Device) -> PathBuf {
    device.directory().join("system/tilo-apps")
}

/// Install every seeded tilolang app this test opens the way a device that carries them holds
/// them: signed packages from the run's build, in the system store its image ships them in
/// (`/usr/share/tilo-apps` on a device, and where the development session holds them), with the
/// build's publisher listed as the system's, as an image lists the key it signs its apps with, so
/// Settings holds what only the system's Settings may. An app the image ships starts at once; one
/// the person installed first asks them what it may reach (Mail declares its mail servers), and
/// their answer is no part of what an open costs.
fn install_tl(device: &mut Device) {
    let system = system_store(device);
    let installed = crate::common::dev_apps::install_named(&system, &TL_APPS);
    crate::common::dev_apps::list_as_the_systems_publisher(&system);
    device.env(package_store::layout::SYSTEM_DIR_ENV, system);
    assert_eq!(
        installed.len(),
        TL_APPS.len(),
        "every seeded tilolang app this test opens is installed: {installed:?}"
    );
    device.seed_apps();
}

/// Take the runtime bundles a device with the seeded tilolang apps carries into `device`'s store of
/// runtimes, and answer the publishers its launcher trusts. A sold device has both in its image; a
/// test bakes them from the programs its run built (`common::dev_apps`).
fn install_runtimes(device: &Device) -> PathBuf {
    crate::common::dev_apps::install_runtimes(&device.directory().join("data/tilo-apps/runtimes"));
    crate::common::dev_apps::runtimes().trusted.clone()
}

/// Start `device`'s session and wait until it shows a workspace: what the applications action
/// opens an app into.
fn start_showing_a_workspace(device: &mut Device) {
    device.start();
    tilo_test_env::wait_for(format!("{} showing a workspace", device.label), || {
        device.showing().filter(|showing| !showing.is_empty())
    });
}

/// The splash budget `app`'s installed package declares, read from the manifest the store that
/// holds it registers: the system store for a seeded tilolang app ([`install_tl`]), the person's
/// own for the rest.
fn budget_ms(device: &Device, app: &str, kind: Kind) -> u32 {
    let store = match kind {
        Kind::Tl => system_store(device),
        Kind::Native => device.store(),
    };
    let registry = std::fs::read_to_string(store.join("registry.toml"))
        .unwrap_or_else(|error| panic!("{}'s app registry: {error}", device.label));
    let manifest_path = registered_manifest(&registry, app)
        .unwrap_or_else(|| panic!("{app} is installed in {}", store.display()));
    let text = std::fs::read_to_string(&manifest_path).unwrap_or_else(|error| {
        panic!(
            "{app}'s installed manifest at {}: {error}",
            manifest_path.display()
        )
    });
    assert!(
        kind != Kind::Tl || declares_splash_budget(&text),
        "{app} declares no splash budget: add `splash_budget: <milliseconds>` to its `app` \
         header, in `apps/tl`, as every seeded tilolang app does, so its manifest promises a \
         person how long its open may take"
    );
    Manifest::from_toml_str(&text)
        .unwrap_or_else(|error| panic!("{app}'s installed manifest: {error}"))
        .entrypoint
        .unwrap_or_else(|| panic!("{app}'s manifest declares the entrypoint it opens with"))
        .splash_budget_ms
}

/// Whether a manifest declares its own `[entrypoint] splash-budget`, rather than leaving the
/// field's default: a tilolang app owes the promise, so its absence is a failure this test names.
fn declares_splash_budget(manifest: &str) -> bool {
    let mut entrypoint = false;
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            entrypoint = line == "[entrypoint]";
        } else if entrypoint && line.starts_with("splash-budget") {
            return true;
        }
    }
    false
}

/// What the session and the app's host reported of a tilolang open, for whoever cuts the cost of
/// an open: the window's own `APP-STARTUP` summary, what handing the instance to its host took
/// (`handed_us`), the stages the host opened in (`stages_us`), and how long after the spawn the
/// window mapped (`spawn_to_map_us`). Empty for an app that reported none of them.
fn tl_open_report(log: &str, app: &str) -> String {
    let mut found: Vec<String> = Vec::new();
    for line in log.lines() {
        if line.contains("APP-STARTUP app=") && line.contains(&format!("app={app} ")) {
            if let Some(at) = line.find("APP-STARTUP") {
                found.push(line[at..].trim().to_owned());
            }
        } else if line.contains("tilolang instance handed over")
            && field(line, "package_id") == Some(app)
        {
            found.push(format!(
                "handed_us={}",
                field(line, "handed_us").unwrap_or("?")
            ));
        } else if line.contains("tilolang instance opened")
            && field(line, "app").map(|value| value.trim_matches('"')) == Some(app)
        {
            found.push(format!(
                "stages_us={}",
                field(line, "stages_us").unwrap_or("?")
            ));
        } else if line.contains("application toplevel mapped")
            && field(line, "package_id") == Some(app)
        {
            found.push(format!(
                "spawn_to_map_us={}",
                field(line, "spawn_to_map_us").unwrap_or("?")
            ));
        }
    }
    found.join("; ")
}

/// The manifest path the registry holds for the entry `app`, as an install wrote it: the rows are
/// `[[entry]]` blocks, each naming its `id` before its `manifest_path`.
fn registered_manifest(registry: &str, app: &str) -> Option<PathBuf> {
    let mut id: Option<String> = None;
    for line in registry.lines().map(str::trim) {
        if let Some(value) = line.strip_prefix("id = ") {
            id = Some(value.trim_matches('"').to_owned());
        } else if let Some(value) = line.strip_prefix("manifest_path = ")
            && id.as_deref() == Some(app)
        {
            return Some(PathBuf::from(value.trim_matches('"')));
        }
    }
    None
}

/// One app's open, as the session's launch timing reported it.
struct Open {
    /// The window asked for to the app's first presented frame: what the splash budget bounds.
    total_ms: f64,
    /// The dispatch phases before the process started (`planned`, `routed`, `registered`), as
    /// the session logged them.
    dispatch: String,
    /// The window asked for to the process starting.
    spawn_ms: f64,
    /// The window asked for to the app's toplevel being mapped.
    map_ms: f64,
    /// When the first frame was presented, in microseconds since the Unix epoch.
    presented_epoch_us: u128,
    /// What the open's own processes (the launcher, the sandbox, the app) ran and waited.
    app: Cpu,
    /// What the session ran and waited over the same span.
    session: Cpu,
}

impl Open {
    /// The open the session logged for `app` in `segment`: the launch's own lines, from the
    /// window asked for through the first presented frame.
    fn logged(segment: &str, app: &str) -> Option<Self> {
        let line = |message: &str| {
            segment
                .lines()
                .find(|line| line.contains(message) && field(line, "package_id") == Some(app))
        };
        let first = line("application first frame presented")?;
        let spawned = line("application launcher spawned");
        Some(Self {
            total_ms: number(first, "request_to_first_present_us") / 1000.0,
            dispatch: spawned
                .and_then(|line| field(line, "dispatch_phases"))
                .unwrap_or("none")
                .to_owned(),
            spawn_ms: spawned.map_or(0.0, |line| number(line, "request_to_spawn_us") / 1000.0),
            map_ms: line("application toplevel mapped")
                .map_or(0.0, |line| number(line, "request_to_map_us") / 1000.0),
            presented_epoch_us: field(first, "presented_epoch_us")?.parse().ok()?,
            app: Cpu::default(),
            session: Cpu::default(),
        })
    }

    /// The CPU the open took: what the session and the open's processes ran, in milliseconds.
    fn work_ms(&self) -> f64 {
        ms(self.app.ran_ns + self.session.ran_ns)
    }

    /// The open's work, what it waited for a core and how long it took, as a failure reports it.
    fn summary(&self) -> String {
        format!(
            "work {:.0} ms (app ran {:.0} ms, waited {:.0} ms; session ran {:.0} ms, waited \
             {:.0} ms), wall {:.0} ms",
            self.work_ms(),
            ms(self.app.ran_ns),
            ms(self.app.waited_ns),
            ms(self.session.ran_ns),
            ms(self.session.waited_ns),
            self.total_ms,
        )
    }

    /// How the session spent this open: the phases before the spawn, the spawn, the toplevel and
    /// the first frame.
    fn phases(&self) -> String {
        format!(
            "{},spawned:{:.0}ms,mapped:{:.0}ms,first-frame:{:.0}ms",
            self.dispatch, self.spawn_ms, self.map_ms, self.total_ms
        )
    }
}

/// The value `name` carries on a line of the session's log, which writes its fields `name=value`.
fn field<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    line.split_whitespace().find_map(|token| {
        token
            .strip_prefix(name)
            .and_then(|rest| rest.strip_prefix('='))
    })
}

/// The number `name` carries on a line, or 0 when the line does not carry it.
fn number(line: &str, name: &str) -> f64 {
    field(line, name)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0.0)
}

/// Open `app` on `device` and return the open the session logged for it: the window asked for to
/// the app's first presented frame, and the work the session and the open's processes did in it.
fn open_and_time(device: &Device, app: &str) -> Open {
    let session = device
        .session_pid()
        .unwrap_or_else(|| panic!("{}'s session runs", device.label));
    let after = device.log().lines().count();
    let watch = Watch::start(session);
    device.open(app);
    device.wait_for_window(app);
    let segment = tilo_test_env::wait_for(
        format!("{app}'s first frame in {}'s log", device.label),
        || {
            let logged = device.log();
            let segment = logged.lines().skip(after).collect::<Vec<_>>().join("\n");
            Open::logged(&segment, app).map(|_| segment)
        },
    );
    let mut open = Open::logged(&segment, app)
        .unwrap_or_else(|| panic!("{app}'s open is in the log it was waited for: {segment}"));
    (open.app, open.session) = watch.until(open.presented_epoch_us);
    open
}

/// `ns` nanoseconds in milliseconds.
fn ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// What a set of threads ran on a core and waited for one, summed, from the kernel's per-thread
/// scheduler statistics (`/proc/<pid>/task/<tid>/schedstat`).
#[derive(Clone, Copy, Default)]
struct Cpu {
    ran_ns: u64,
    waited_ns: u64,
}

impl Cpu {
    fn add(self, other: Self) -> Self {
        Self {
            ran_ns: self.ran_ns + other.ran_ns,
            waited_ns: self.waited_ns + other.waited_ns,
        }
    }

    fn since(self, earlier: Self) -> Self {
        Self {
            ran_ns: self.ran_ns.saturating_sub(earlier.ran_ns),
            waited_ns: self.waited_ns.saturating_sub(earlier.waited_ns),
        }
    }
}

/// Each live thread of `pid` and what it has run and waited.
fn threads(pid: u32) -> Vec<(u32, Cpu)> {
    let Ok(tasks) = std::fs::read_dir(format!("/proc/{pid}/task")) else {
        return Vec::new();
    };
    tasks
        .filter_map(|task| {
            let task = task.ok()?;
            let tid = task.file_name().to_str()?.parse().ok()?;
            let stat = std::fs::read_to_string(task.path().join("schedstat")).ok()?;
            let mut fields = stat.split_whitespace().map(str::parse::<u64>);
            Some((
                tid,
                Cpu {
                    ran_ns: fields.next()?.ok()?,
                    waited_ns: fields.next()?.ok()?,
                },
            ))
        })
        .collect()
}

/// The parent of process `pid`: the field after the state in `/proc/<pid>/stat`, read after the
/// command name, which may hold spaces and parentheses.
fn parent(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// The processes running now.
fn processes() -> Vec<u32> {
    std::fs::read_dir("/proc")
        .map(|entries| {
            entries
                .filter_map(|entry| entry.ok()?.file_name().to_str()?.parse().ok())
                .collect()
        })
        .unwrap_or_default()
}

/// One reading of an open's work: when it was taken, what the session's threads have run, and
/// what the processes the open started have run.
struct Sample {
    at_us: u128,
    session: Cpu,
    started: Cpu,
}

/// Samples, every couple of milliseconds, what the session and each process it starts after the
/// watch begins have run: an open's processes, which run under the session, and nothing that ran
/// before. A thread that ends keeps what it last ran, so a short-lived process counts too, to
/// within one sample.
struct Watch {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<Vec<Sample>>,
}

impl Watch {
    fn start(session: u32) -> Self {
        let before: HashSet<u32> = processes().into_iter().collect();
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            let mut under: HashMap<u32, bool> = HashMap::new();
            let mut session_threads: HashMap<u32, Cpu> = HashMap::new();
            let mut started_threads: HashMap<(u32, u32), Cpu> = HashMap::new();
            let mut samples = Vec::new();
            loop {
                for (tid, cpu) in threads(session) {
                    session_threads.insert(tid, cpu);
                }
                for pid in processes() {
                    if pid == session
                        || before.contains(&pid)
                        || !descends(pid, session, &mut under)
                    {
                        continue;
                    }
                    for (tid, cpu) in threads(pid) {
                        started_threads.insert((pid, tid), cpu);
                    }
                }
                samples.push(Sample {
                    at_us: u128::from(tilo_clock::unix_now_ns()) / 1000,
                    session: session_threads
                        .values()
                        .fold(Cpu::default(), |a, b| a.add(*b)),
                    started: started_threads
                        .values()
                        .fold(Cpu::default(), |a, b| a.add(*b)),
                });
                if stopped.load(Ordering::Relaxed) {
                    return samples;
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        });
        Self { stop, thread }
    }

    /// What the open's processes and the session ran and waited from the watch's start to the
    /// first sample at or after `epoch_us`: the sample after the moment rather than before it, so
    /// a coarse sample counts more work and never less.
    fn until(self, epoch_us: u128) -> (Cpu, Cpu) {
        self.stop.store(true, Ordering::Relaxed);
        let samples = self.thread.join().expect("the watch samples until stopped");
        let first = samples
            .first()
            .expect("the watch takes a sample before it stops");
        let at = samples
            .iter()
            .find(|sample| sample.at_us >= epoch_us)
            .or_else(|| samples.last())
            .expect("the watch takes a sample before it stops");
        (at.started, at.session.since(first.session))
    }
}

/// Whether `pid` runs under `session`, its parents walked up to it, remembered in `under`.
fn descends(pid: u32, session: u32, under: &mut HashMap<u32, bool>) -> bool {
    if let Some(known) = under.get(&pid) {
        return *known;
    }
    let answer = match parent(pid) {
        Some(parent) if parent == session => true,
        Some(parent) if parent > 1 && parent != pid => descends(parent, session, under),
        _ => false,
    };
    under.insert(pid, answer);
    answer
}

/// The session the budget times, in the directory that holds the launcher it starts apps
/// through, where an installed session finds its launcher: the development session's own
/// optimised build, `session-host`'s piece, which t.toml's `app-open-budget` hands its runs as
/// `TILO_TIMED_PROGRAMS`. Its passes are what the budget counts: the tests' own debug build spends
/// several times the work on the same pass, so a run handed no optimised one has nothing to judge
/// and says so.
fn timed_session() -> PathBuf {
    let Some(programs) = std::env::var_os("TILO_TIMED_PROGRAMS").map(PathBuf::from) else {
        panic!(
            "no optimised session to time: the budget is about the development session's \
             optimised build, which `t test app-open-budget` hands over as \
             TILO_TIMED_PROGRAMS (the `session-host` check's programs). Set it to a directory \
             holding tilo-session and tilo-launcher built with `--profile lounge-local \
             --features tilo-session/dev-overrides,launcher/dev-overrides`"
        );
    };
    for program in ["tilo-session", "tilo-launcher"] {
        assert!(
            programs.join(program).is_file(),
            "TILO_TIMED_PROGRAMS ({}) holds no {program}",
            programs.display()
        );
    }
    programs.join("tilo-session")
}

/// One busy thread per core of the job, spinning until it is dropped: the CPU contention the
/// loaded pass opens under.
struct Load {
    running: Arc<AtomicBool>,
    threads: Vec<std::thread::JoinHandle<()>>,
}

impl Load {
    fn start() -> Self {
        let cores = std::thread::available_parallelism().map_or(1, std::num::NonZeroUsize::get);
        let running = Arc::new(AtomicBool::new(true));
        let threads = (0..cores)
            .map(|_| {
                let running = Arc::clone(&running);
                std::thread::spawn(move || {
                    while running.load(Ordering::Relaxed) {
                        std::hint::spin_loop();
                    }
                })
            })
            .collect();
        Self { running, threads }
    }
}

impl Drop for Load {
    fn drop(&mut self) {
        self.running.store(false, Ordering::Relaxed);
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// Every installed app opens within the splash budget its own manifest declares, counted as the
/// work the open takes, idle and while the job's cores are all busy.
#[test]
fn every_installed_app_opens_within_the_budget_its_manifest_declares() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let session = timed_session();
    let ada = Person::new("Ada");
    let apps: Vec<&str> = APPS.iter().chain(TL_APPS.iter()).copied().collect();

    let mut idle = ada.device("Ada's laptop");
    idle.run_session(session.clone());
    for app in APPS {
        install(&idle, app);
    }
    install_tl(&mut idle);
    let trusted = install_runtimes(&idle);
    idle.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    start_showing_a_workspace(&mut idle);
    let budgets: Vec<u32> = APPS
        .iter()
        .map(|app| budget_ms(&idle, app, Kind::Native))
        .chain(TL_APPS.iter().map(|app| budget_ms(&idle, app, Kind::Tl)))
        .collect();
    let idle_opens: Vec<Open> = apps.iter().map(|app| open_and_time(&idle, app)).collect();
    idle.stop();

    let mut loaded = ada.device("Ada's busy laptop");
    loaded.run_session(session);
    for app in APPS {
        install(&loaded, app);
    }
    install_tl(&mut loaded);
    let trusted = install_runtimes(&loaded);
    loaded.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    start_showing_a_workspace(&mut loaded);
    let load = Load::start();
    let loaded_opens: Vec<Open> = apps.iter().map(|app| open_and_time(&loaded, app)).collect();
    drop(load);
    loaded.stop();

    let mut over = Vec::new();
    for ((app, budget), (idle_open, loaded_open)) in apps
        .iter()
        .zip(&budgets)
        .zip(idle_opens.iter().zip(&loaded_opens))
    {
        // A drift upward toward a budget shows in a passing run's log as it does in a failing
        // one's: the budget and the work each open took, and for a tilolang app what its window
        // and its host reported of the open, which its owner cuts the cost by.
        println!(
            "{app}: budget {budget} ms of work; idle {:.0} ms of work, {:.0} ms wall; loaded \
             {:.0} ms of work, {:.0} ms wall",
            idle_open.work_ms(),
            idle_open.total_ms,
            loaded_open.work_ms(),
            loaded_open.total_ms,
        );
        let tl = if TL_APPS.contains(app) {
            let idle_report = tl_open_report(&idle.log(), app);
            let loaded_report = tl_open_report(&loaded.log(), app);
            println!("{app}: tl idle {idle_report}");
            println!("{app}: tl loaded {loaded_report}");
            format!("\n  tl idle   {idle_report}\n  tl loaded {loaded_report}")
        } else {
            String::new()
        };
        if idle_open.work_ms() > f64::from(*budget) || loaded_open.work_ms() > f64::from(*budget) {
            let pad = " ".repeat(9);
            over.push(format!(
                "{app}: budget {budget} ms of work\n  idle   {}\n{pad}{}\n  loaded {}\n{pad}{}{tl}",
                idle_open.summary(),
                idle_open.phases(),
                loaded_open.summary(),
                loaded_open.phases(),
            ));
        }
    }
    assert!(
        over.is_empty(),
        "these apps take more work to open than the splash budget their installed manifests \
         declare:\n{}",
        over.join("\n")
    );
}

/// An app's window shows the frame it was mapped with at once: between the compositor mapping its
/// toplevel and presenting its first frame there is one dispatch of the session's loop, not a
/// wait on anything else the session does. 910 ms there was a whole open's budget on its own.
#[test]
fn an_apps_first_frame_is_mapped_without_waiting_a_second_one() {
    const APP: &str = "so.tilo.notes";
    let _settled = tilo_ui_base::motion::testing::settled();
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    // The session finds the launcher beside its own program, as an installed one does.
    let session = timed_session();
    device.run_session(session);
    install_tl(&mut device);
    let trusted = install_runtimes(&device);
    device.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    device.start();
    tilo_test_env::wait_for(format!("{} showing a workspace", device.label), || {
        device.showing().filter(|showing| !showing.is_empty())
    });
    let after = device.log().lines().count();
    device.open(APP);
    device.wait_for_window(APP);
    let segment = tilo_test_env::wait_for(
        format!("{APP}'s first frame in {}'s log", device.label),
        || {
            let log = device.log();
            let segment = log.lines().skip(after).collect::<Vec<_>>().join("\n");
            Open::logged(&segment, APP).map(|_| segment)
        },
    );
    let presented = segment
        .lines()
        .find(|line| {
            line.contains("application first frame presented")
                && field(line, "package_id") == Some(APP)
        })
        .unwrap_or_else(|| panic!("{APP}'s first frame in the open's log: {segment}"));
    let wait_us = number(presented, "map_to_first_present_us");
    assert!(
        wait_us <= 100_000.0,
        "{APP}'s first frame was presented {wait_us} us after its toplevel was mapped; it must be \
         within 100 ms of it, one dispatch of the session's loop:\n  {presented}\n  the open's \
         phases:\n{}",
        open_phase_lines(&segment),
    );
    device.stop();
}

/// The frame that shows a window comes within the bar a person does not notice: from asking for
/// an app already on the device to the first frame its window is presented, 656 ms — the time the
/// Rust launcher took for the same open — and the bound only goes down as the open's causes are
/// removed.
#[test]
fn an_apps_open_reaches_its_first_frame_within_the_bar() {
    const APP: &str = "so.tilo.notes";
    const BAR_MS: f64 = 656.0;
    let _settled = tilo_ui_base::motion::testing::settled();
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    let session = timed_session();
    device.run_session(session);
    install_tl(&mut device);
    let trusted = install_runtimes(&device);
    device.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    device.start();
    tilo_test_env::wait_for(format!("{} showing a workspace", device.label), || {
        device.showing().filter(|showing| !showing.is_empty())
    });
    let open = open_and_time(&device, APP);
    assert!(
        open.total_ms <= BAR_MS,
        "{APP}'s first frame was presented {:.0} ms after it was asked for; the bar is \
         {BAR_MS:.0} ms:\n  {}\n  {}",
        open.total_ms,
        open.summary(),
        open.phases(),
    );
    device.stop();
}

/// Where Chat's open spends its time, from the person's ask to its channels on screen, on one
/// timeline: the session's spawn, map and first presented frame, the spare window's bind, the
/// host's stages of its instance (its module read, its route joined, its instance run) and the
/// first frame the window drew of its instance's own view rather than the loading state. Every
/// step is printed as milliseconds after the ask, so whoever cuts the open's cost sees which
/// step holds it; the test holds the open to showing the app's view at all.
#[test]
fn a_tilolang_apps_open_says_where_its_time_went() {
    const APP: &str = "so.tilo.chat";
    let _settled = tilo_ui_base::motion::testing::settled();
    let ada = Person::new("Ada");
    let mut device = ada.device("Ada's laptop");
    device.run_session(timed_session());
    install_tl(&mut device);
    let trusted = install_runtimes(&device);
    device.env("TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE", trusted);
    start_showing_a_workspace(&mut device);
    // A first open warms what every open shares, as a person's session has by the time they open
    // an app: the timeline that counts is the second's, of an open rather than of a session's
    // start. Both are printed.
    for app in ["so.tilo.notes", APP] {
        let segment = open_until_drawn(&device, app);
        println!(
            "{app}: the open's timeline, ms after the ask\n{}\n{app}: its lines\n{}",
            timeline(&segment, app),
            open_phase_lines(&segment)
                .lines()
                .filter(|line| line.contains(app))
                .collect::<Vec<_>>()
                .join("\n"),
        );
    }
    device.stop();
}

/// Open `app` on `device` and wait until its window drew the app's own view: the session's log
/// from the ask on. Bounded well under the suite's hang bound, so an open that never shows its
/// view fails with what the log says rather than ending the run with nothing.
fn open_until_drawn(device: &Device, app: &str) -> String {
    const BOUND: Duration = Duration::from_secs(120);
    let after = device.log().lines().count();
    device.open(app);
    let deadline = std::time::Instant::now() + BOUND;
    // The host's own lines reach the log through the daemon's relay, after the window's: once
    // the view is drawn, its first turns are waited for a little.
    let mut drawn_at = None;
    loop {
        let log = device.log();
        let segment = log.lines().skip(after).collect::<Vec<_>>().join("\n");
        let drawn = segment.lines().any(|line| {
            line.contains("a tilolang window drew its instance's first view")
                && field(line, "package_id") == Some(app)
        });
        if drawn && Open::logged(&segment, app).is_some() {
            let since = *drawn_at.get_or_insert_with(std::time::Instant::now);
            let turns = segment.lines().any(|line| {
                line.contains("a tilolang instance ran its first turns")
                    && field(line, "app").map(|value| value.trim_matches('"')) == Some(app)
            });
            if turns || since.elapsed() >= Duration::from_secs(3) {
                return segment;
            }
        }
        if std::time::Instant::now() >= deadline {
            // A backtrace's frames say less than the lines around them: the log without them.
            let said: Vec<&str> = segment
                .lines()
                .filter(|line| {
                    let line = line.trim_start();
                    !(line.starts_with("at ")
                        || line
                            .split_once(": ")
                            .is_some_and(|(frame, _)| frame.parse::<u32>().is_ok()))
                })
                .map(|line| line.get(..400).unwrap_or(line))
                .collect();
            let from = said.len().saturating_sub(400);
            panic!(
                "{app} showed no view of its own within {BOUND:?} of its open:\n  the open's \
                 phases:\n{}\n  the log since the ask, without backtraces:\n{}",
                open_phase_lines(&segment),
                said[from..].join("\n"),
            );
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The timeline of `app`'s open in `segment`, one step a line, each at its milliseconds after
/// the ask: what [`a_tilolang_apps_open_says_where_its_time_went`] prints.
fn timeline(segment: &str, app: &str) -> String {
    let line = |message: &str, key: &str| {
        segment.lines().find(|line| {
            line.contains(message)
                && field(line, key).map(|value| value.trim_matches('"')) == Some(app)
        })
    };
    let first = line("application first frame presented", "package_id")
        .unwrap_or_else(|| panic!("{app}'s first frame in the open's log: {segment}"));
    let request_epoch_us =
        number(first, "presented_epoch_us") - number(first, "request_to_first_present_us");
    let at = |epoch_us: f64| (epoch_us - request_epoch_us) / 1000.0;
    let mut steps: Vec<(f64, String)> = Vec::new();
    if let Some(spawned) = line("application launcher spawned", "package_id") {
        steps.push((
            number(spawned, "request_to_spawn_us") / 1000.0,
            format!(
                "spawned (dispatch {})",
                field(spawned, "dispatch_phases").unwrap_or("none")
            ),
        ));
    }
    if let Some(handed) = line("tilolang instance handed over", "package_id") {
        steps.push((
            f64::NAN,
            format!(
                "the daemon handed the instance over in {:.1} ms ({}; {} of {} parts compiled)",
                number(handed, "handed_us") / 1000.0,
                field(handed, "steps_us").unwrap_or("?"),
                field(handed, "cached").unwrap_or("?"),
                field(handed, "parts").unwrap_or("?"),
            ),
        ));
    }
    let drawn = line(
        "a tilolang window drew its instance's first view",
        "package_id",
    );
    if let Some(spare) = drawn.filter(|line| field(line, "bound_epoch_us").is_some()) {
        let bound = at(number(spare, "bound_epoch_us"));
        steps.push((
            bound,
            format!(
                "the spare window was bound (module {:.1} ms, surface {:.1} ms, bind {:.1} ms, \
                 adopt {:.1} ms)",
                number(spare, "module_us") / 1000.0,
                number(spare, "surface_us") / 1000.0,
                number(spare, "bind_us") / 1000.0,
                number(spare, "adopt_us") / 1000.0,
            ),
        ));
    }
    if let Some(opened) = line("tilolang instance opened", "app") {
        let received = at(number(opened, "received_epoch_us"));
        steps.push((received, "the host received the instance".to_owned()));
        for (key, what) in [
            ("stages_us", "the host's instance"),
            ("join_us", "its connection's join"),
        ] {
            for stage in field(opened, key)
                .unwrap_or("")
                .trim_matches('"')
                .split(',')
            {
                if let Some((name, us)) = stage.split_once('=') {
                    let us: f64 = us.parse().unwrap_or(0.0);
                    steps.push((received + us / 1000.0, format!("{what}: {name}")));
                }
            }
        }
    }
    // The host's first turns, on one line said again as they run, so the last one holds them
    // all: `began@took:changed[steps|scopes]` each.
    let last_turns = segment.lines().rfind(|line| {
        line.contains("a tilolang instance ran its first turns")
            && field(line, "app").map(|value| value.trim_matches('"')) == Some(app)
    });
    if let Some(turns) = last_turns {
        let turns = field(turns, "turns").unwrap_or("").trim_matches('"');
        for (number, turn) in turns.split(';').enumerate() {
            let Some((began, rest)) = turn.split_once('@') else {
                continue;
            };
            let (took, rest) = rest.split_once(':').unwrap_or((rest, ""));
            let (turned, detail) = rest.split_once('[').unwrap_or((rest, ""));
            let detail = detail.trim_end_matches(']');
            let (parts, scopes) = detail.split_once('|').unwrap_or((detail, ""));
            steps.push((
                at(began.parse().unwrap_or(0.0)),
                format!(
                    "the host ran turn {} in {:.1} ms (changed: {turned}; {parts}; scopes {scopes})",
                    number + 1,
                    took.parse::<f64>().unwrap_or(0.0) / 1000.0,
                ),
            ));
        }
    }
    if let Some(mapped) = line("application toplevel mapped", "package_id") {
        steps.push((
            number(mapped, "request_to_map_us") / 1000.0,
            "mapped".to_owned(),
        ));
    }
    steps.push((
        number(first, "request_to_first_present_us") / 1000.0,
        format!(
            "first frame presented ({})",
            field(first, "present_phases").unwrap_or("")
        ),
    ));
    if let Some(drawn) = drawn {
        for (key, what) in [
            ("connected_epoch_us", "the window connected to its instance"),
            (
                "composed_epoch_us",
                "the window composed the instance's first tree",
            ),
            ("drawn_epoch_us", "the window drew the app's own view"),
        ] {
            let epoch_us = field(drawn, key)
                .map(|value| value.trim_start_matches("Some(").trim_end_matches(')'))
                .and_then(|value| value.parse::<f64>().ok());
            if let Some(epoch_us) = epoch_us {
                steps.push((at(epoch_us), what.to_owned()));
            }
        }
    }
    steps.sort_by(|a, b| a.0.total_cmp(&b.0));
    steps
        .iter()
        .map(|(ms, step)| {
            if ms.is_nan() {
                format!("  {:>8}  {step}", "")
            } else {
                format!("  {ms:>8.1}  {step}")
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The lines of `segment` that say where an open's time went, indented for a failure's message.
fn open_phase_lines(segment: &str) -> String {
    segment
        .lines()
        .filter(|line| line.contains("tilo::launch_latency") || line.contains("APP-STARTUP"))
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n")
}
