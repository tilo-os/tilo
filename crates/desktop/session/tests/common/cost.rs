//! What a session spends, read from the kernel, and the optimised session and device a test times.
//!
//! A test job shares its node, so the wall clock of what the session does mostly measures how long
//! its threads waited for a core; the time they ran is the work it did. These read that work from
//! the kernel's per-thread scheduler statistics (`/proc/<pid>/task/<tid>/schedstat`), and set a
//! device up with the development session's own optimised programs, which is what a person runs:
//! the tests' debug build spends several times the work on the same pass.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::path::PathBuf;
use std::time::Duration;

use crate::common::people::Device;

/// The seeded tilolang apps a device carries in place of the Rust apps they replaced, by package
/// id: the apps of `apps/tl`, each an installed package of its own. An app stands after the apps
/// it uses (Calendar uses Settings and Mail), as a store installs nothing whose imports it does
/// not hold.
pub const SEEDED_APPS: [&str; 7] = [
    "so.tilo.settings",
    "so.tilo.mail",
    "so.tilo.calendar",
    "so.tilo.notes",
    "so.tilo.tasks",
    "so.tilo.chat",
    "so.tilo.tube",
];

/// What a set of threads ran on a core and waited for one, summed.
#[derive(Clone, Copy, Default)]
pub struct Cpu {
    pub ran_ns: u64,
    pub waited_ns: u64,
}

impl Cpu {
    #[must_use]
    pub fn add(self, other: Self) -> Self {
        Self {
            ran_ns: self.ran_ns + other.ran_ns,
            waited_ns: self.waited_ns + other.waited_ns,
        }
    }

    #[must_use]
    pub fn since(self, earlier: Self) -> Self {
        Self {
            ran_ns: self.ran_ns.saturating_sub(earlier.ran_ns),
            waited_ns: self.waited_ns.saturating_sub(earlier.waited_ns),
        }
    }

    /// What these threads ran, in milliseconds.
    #[must_use]
    pub fn ran_ms(self) -> f64 {
        ms(self.ran_ns)
    }
}

/// `ns` nanoseconds in milliseconds.
#[must_use]
pub fn ms(ns: u64) -> f64 {
    Duration::from_nanos(ns).as_secs_f64() * 1000.0
}

/// Each live thread of `pid` and what it has run and waited.
#[must_use]
pub fn threads(pid: u32) -> Vec<(u32, Cpu)> {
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

/// What `pid`'s threads have run, summed by thread name: the threads a session keeps one of each
/// of share a name, and a failure names what burned rather than which thread ids did.
#[must_use]
pub fn by_name(pid: u32) -> Vec<(String, Cpu)> {
    let mut named: Vec<(String, Cpu)> = Vec::new();
    for (tid, cpu) in threads(pid) {
        let name = std::fs::read_to_string(format!("/proc/{pid}/task/{tid}/comm"))
            .unwrap_or_default()
            .trim()
            .to_owned();
        match named.iter_mut().find(|(held, _)| *held == name) {
            Some((_, held)) => *held = held.add(cpu),
            None => named.push((name, cpu)),
        }
    }
    named.sort_by_key(|(_, cpu)| std::cmp::Reverse(cpu.ran_ns));
    named
}

/// The session the tests time: the development session's own optimised build, which t.toml's
/// `app-open-budget` hands its runs as `TILO_TIMED_PROGRAMS`, in the directory that also holds the
/// launcher it starts apps through, where an installed session finds its launcher.
#[must_use]
pub fn timed_session() -> PathBuf {
    let Some(programs) = std::env::var_os("TILO_TIMED_PROGRAMS").map(PathBuf::from) else {
        panic!(
            "no optimised session to time: the measurement is about the development session's \
             optimised build, which `t test app-open-budget` hands over as TILO_TIMED_PROGRAMS \
             (the `session-host` check's programs). Set it to a directory holding tilo-session and \
             tilo-launcher built with `--profile lounge-local --features \
             tilo-session/dev-overrides,launcher/dev-overrides`"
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

/// The store `device`'s image ships its apps in, as `/usr/share/tilo-apps` is a device's.
#[must_use]
pub fn system_store(device: &Device) -> PathBuf {
    device.directory().join("system/tilo-apps")
}

/// Install every seeded tilolang app the way a device that carries them holds them: signed
/// packages from the run's build, in the system store its image ships them in
/// (`/usr/share/tilo-apps` on a device, and where the development session holds them), with the
/// build's publisher listed as the system's, as an image lists the key it signs its apps with. An
/// app the image ships starts at once; one the person installed first asks them what it may
/// reach, and their answer is no part of what an app costs to open.
pub fn install_seeded_apps(device: &mut Device) {
    let system = system_store(device);
    let installed = crate::common::dev_apps::install_named(&system, &SEEDED_APPS);
    crate::common::dev_apps::list_as_the_systems_publisher(&system);
    device.env(package_store::layout::SYSTEM_DIR_ENV, system);
    assert_eq!(
        installed.len(),
        SEEDED_APPS.len(),
        "every seeded tilolang app is installed: {installed:?}"
    );
    device.seed_apps();
}

/// Take the runtime bundles a device with the seeded tilolang apps carries into `device`'s store of
/// runtimes, and answer the publishers its launcher trusts. A sold device has both in its image; a
/// test bakes them from the programs its run built (`common::dev_apps`).
#[must_use]
pub fn install_runtimes(device: &Device) -> PathBuf {
    crate::common::dev_apps::install_runtimes(&device.directory().join("data/tilo-apps/runtimes"));
    crate::common::dev_apps::runtimes().trusted.clone()
}

/// Start `device`'s session and wait until it shows a workspace: what the applications action
/// opens an app into.
pub fn start_showing_a_workspace(device: &mut Device) {
    device.start();
    tilo_test_env::wait_for(format!("{} showing a workspace", device.label), || {
        device.showing().filter(|showing| !showing.is_empty())
    });
}
