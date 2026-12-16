//! Why an app's long-lived connection does not run on this device, and when this device may try
//! it again.
//!
//! A start that fails the same way is retried with a wait that doubles, up to a cap, so a failing
//! app is not started in a loop. What counts as the same failure is its [`Kind`]: a program that
//! ended by the same exit code or signal, a start refused in the same words, or a connection that
//! came up and then ended soon after. A crash loop therefore backs off too, and no two different
//! faults merge. After [`Retry::identical`] failures of one kind in a row it stops, and the app's
//! row says why, in its own words or its launcher's first error lines; so does a start refused
//! for a reason no time mends, such as a runtime the app needs that is not installed. A stopped app
//! is still looked at after the cap, by a start that refuses without starting anything: that is
//! how a reinstall, or a runtime that arrived, is found. A connection that ran for
//! [`Retry::settled`] forgets its failures, a connector that came up forgets the failures of
//! starting it, and opening the app or stopping its connection forgets them at once. A refusal
//! given while a failure is waiting out its wait is no failure of its own: only a start that ran,
//! or a start that was refused before it ran, is recorded.

use std::collections::BTreeMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use tilo_lock::MutexRecover as _;
use tilo_workspace_service::work::StartRefusal;

/// Which connection: the workspace, and the app.
type Key = (String, String);

/// How this device retries a connection that failed, whether it never came up or ended soon
/// after it did: the first wait, doubled per failure up to `cap`, how long a run must last
/// before its failures are forgotten, and how many identical failures in a row stop it until
/// something changes.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Retry {
    /// How long after the first failure the next start comes.
    pub first: Duration,
    /// The longest a wait grows to, and how often a stopped app is looked at again.
    pub cap: Duration,
    /// How long a connection that came up must run for its failures to be forgotten: one that
    /// ends before this is a failure like any other, so a crash loop backs off too.
    pub settled: Duration,
    /// How many times the same failure in a row stops the app here.
    pub identical: u32,
}

impl Default for Retry {
    fn default() -> Self {
        Self {
            first: Duration::from_secs(5),
            cap: Duration::from_secs(300),
            settled: Duration::from_secs(60),
            identical: 3,
        }
    }
}

impl Retry {
    /// How long to wait after `attempt` failures in a row, when it has not stopped.
    fn wait(self, attempt: u32) -> Duration {
        let doublings = attempt.saturating_sub(1).min(16);
        self.first.saturating_mul(1_u32 << doublings).min(self.cap)
    }
}

/// What a failed start was, as this device counts the same failure: two starts that ended the same
/// way, or were refused in the same words, are one failure repeating, and no two different kinds
/// merge — an exit code is not a signal, a refused manifest is not a refused launcher, and a
/// start failure is never a connection that came up and ended soon after.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Kind {
    /// It was started and ended before it came up: its exit code, or the signal that ended it.
    NotStarted {
        code: Option<i32>,
        signal: Option<i32>,
    },
    /// A start was refused before it ran, in these words: a manifest that does not read, a
    /// launcher that fails, a device that serves no such launch.
    Refused(String),
    /// It came up and ended soon after, and its last words are its reason.
    EndedSoon,
}

/// One app's connection that did not come up on this device.
struct Failure {
    /// What the last failed start said, as the app or its launcher did.
    reason: String,
    /// What kind of failure it was, which is what "the same failure" counts.
    kind: Kind,
    /// How many times in a row this same kind stopped it.
    attempts: u32,
    /// The runtime the app needs and this device does not have, when that is why it stopped.
    missing: Option<String>,
    /// The installed package the start ran, as its payload lives: a reinstall is another one,
    /// which is a change that mends the failure.
    package: String,
    /// When this device may try again: the cap once it stopped, so a change is found.
    at: Instant,
    /// Whether it stopped until something changes.
    stopped: bool,
}

/// The apps whose connections this device stopped starting, by workspace and app.
pub(crate) struct Failures {
    by_key: Mutex<BTreeMap<Key, Failure>>,
    /// Moves when what the rows say of an app changes, so every view of them reads again.
    moved: tokio::sync::watch::Sender<u64>,
}

impl Default for Failures {
    fn default() -> Self {
        Self {
            by_key: Mutex::new(BTreeMap::new()),
            moved: tokio::sync::watch::Sender::new(0),
        }
    }
}

impl Failures {
    /// Why this device may not start `app`'s connection in `workspace` now, when it may not: the
    /// failure's reason and the wait still to go. `None` when the start may run, including when a
    /// change mended the failure, which it forgets.
    ///
    /// `package` is the installed package a start would run, and `runtime_installed` says
    /// whether a runtime the app needed is here now.
    pub(crate) fn waiting(
        &self,
        workspace: &str,
        app: &str,
        package: &str,
        runtime_installed: impl FnOnce(&str) -> bool,
        retry: Retry,
    ) -> Option<StartRefusal> {
        let key = (workspace.to_owned(), app.to_owned());
        let mut known = self.by_key.lock_recover();
        let failure = known.get(&key)?;
        if failure.package != package || failure.missing.as_deref().is_some_and(runtime_installed) {
            known.remove(&key);
            drop(known);
            self.moved();
            return None;
        }
        if !failure.stopped && Instant::now() >= failure.at {
            return None;
        }
        let again = failure.at.saturating_duration_since(Instant::now());
        Some(StartRefusal {
            reason: failure.reason.clone(),
            again: if failure.stopped { retry.cap } else { again },
        })
    }

    /// Record that a start of `app`'s connection in `workspace` failed: `kind` is what failed, in
    /// `reason`'s words, and says how long until the next one, and after enough of the same, that
    /// it stopped. `missing` names the runtime the app needs that is not installed, which stops it
    /// at once.
    #[must_use]
    pub(crate) fn failed(
        &self,
        workspace: &str,
        app: &str,
        package: &str,
        kind: Kind,
        reason: String,
        missing: Option<&str>,
        retry: Retry,
    ) -> StartRefusal {
        let key = (workspace.to_owned(), app.to_owned());
        let mut known = self.by_key.lock_recover();
        let failure = known.entry(key).or_insert_with(|| Failure {
            reason: reason.clone(),
            kind: kind.clone(),
            attempts: 0,
            missing: None,
            package: package.to_owned(),
            at: Instant::now(),
            stopped: false,
        });
        let was_stopped = failure.stopped;
        let was_kind = failure.kind.clone();
        let kind_changed = was_kind != kind;
        let failed_again = failure.kind == kind && failure.missing.as_deref() == missing;
        failure.attempts = if failed_again {
            failure.attempts.saturating_add(1)
        } else {
            1
        };
        failure.reason.clone_from(&reason);
        failure.kind = kind;
        package.clone_into(&mut failure.package);
        failure.missing = missing.map(str::to_owned);
        failure.stopped = missing.is_some() || failure.attempts >= retry.identical;
        let wait = if failure.stopped {
            retry.cap
        } else {
            retry.wait(failure.attempts)
        };
        failure.at = Instant::now()
            .checked_add(wait)
            .unwrap_or_else(Instant::now);
        let stopped = failure.stopped;
        drop(known);
        if stopped && (!was_stopped || kind_changed) {
            self.moved();
        }
        StartRefusal {
            reason,
            again: wait,
        }
    }

    /// Forget what this device saw of `app`'s connection in `workspace`: a person opened or
    /// stopped it, and the next turn asks for it again.
    pub(crate) fn forget(&self, workspace: &str, app: &str) {
        let forgotten = self
            .by_key
            .lock_recover()
            .remove(&(workspace.to_owned(), app.to_owned()));
        if forgotten.is_some_and(|failure| failure.stopped) {
            self.moved();
        }
    }

    /// The connector of `app`'s connection in `workspace` came up: the failures of starting it are
    /// over, and are forgotten. A connection that came up and ended soon after is another matter,
    /// kept until it runs its span.
    pub(crate) fn started(&self, workspace: &str, app: &str) {
        let key = (workspace.to_owned(), app.to_owned());
        let mut known = self.by_key.lock_recover();
        let was_start_failure = known
            .get(&key)
            .is_some_and(|failure| failure.kind != Kind::EndedSoon);
        if was_start_failure {
            known.remove(&key);
            drop(known);
            self.moved();
        }
    }

    /// Every app whose connection is stopped here, with why, for the rows that say it: an app
    /// stopped in any workspace reads so on this device.
    #[must_use]
    pub(crate) fn stopped_rows(&self) -> Vec<(String, String)> {
        self.by_key
            .lock_recover()
            .iter()
            .filter(|(_, failure)| failure.stopped)
            .map(|((_, app), failure)| (app.clone(), failure.reason.clone()))
            .collect()
    }

    /// Whether this device stopped starting `app`'s connection in `workspace`: it fails at start
    /// the same way every time, until something changes.
    #[must_use]
    pub(crate) fn stopped(&self, workspace: &str, app: &str) -> bool {
        self.by_key
            .lock_recover()
            .get(&(workspace.to_owned(), app.to_owned()))
            .is_some_and(|failure| failure.stopped)
    }

    /// A watch that moves when what a row says of an app changes.
    #[must_use]
    pub(crate) fn watch(&self) -> tokio::sync::watch::Receiver<u64> {
        self.moved.subscribe()
    }

    fn moved(&self) {
        self.moved
            .send_modify(|revision| *revision = revision.wrapping_add(1));
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        reason = "test fixtures: a failed step is the assertion"
    )]

    use std::time::Duration;

    use super::{Failures, Kind, Retry};

    fn retry() -> Retry {
        Retry {
            first: Duration::from_secs(4),
            cap: Duration::from_secs(300),
            settled: Duration::from_secs(60),
            identical: 3,
        }
    }

    fn not_started() -> Kind {
        Kind::NotStarted {
            code: Some(2),
            signal: None,
        }
    }

    /// A start that failed the same way waits longer each time, whatever its own output said:
    /// the same exit code is the same failure, and its output's timestamps are not part of it.
    #[test]
    fn a_start_failing_the_same_way_waits_longer_each_time() {
        let failures = Failures::default();
        let first = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            not_started(),
            "it ended (exit status: 2): 12:00:01 said one thing".to_owned(),
            None,
            retry(),
        );
        let second = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            not_started(),
            "it ended (exit status: 2): 12:00:09 said another".to_owned(),
            None,
            retry(),
        );
        assert_eq!(first.again, Duration::from_secs(4));
        assert_eq!(second.again, Duration::from_secs(8), "the wait doubled");
    }

    /// Different kinds are never one failure repeating: an exit code is not a signal, and a start
    /// that failed is not a connection that came up and ended soon.
    #[test]
    fn different_kinds_do_not_merge() {
        let failures = Failures::default();
        let same = "it ended as it started (exit status: 2)".to_owned();
        let _ = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            not_started(),
            same.clone(),
            None,
            retry(),
        );
        let signalled = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            Kind::NotStarted {
                code: None,
                signal: Some(15),
            },
            same.clone(),
            None,
            retry(),
        );
        assert_eq!(
            signalled.again,
            Duration::from_secs(4),
            "a signal after an exit code is a new failure, not the same one again"
        );
        let ended = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            Kind::EndedSoon,
            same,
            None,
            retry(),
        );
        assert_eq!(
            ended.again,
            Duration::from_secs(4),
            "a connection that ended soon is not a start that failed"
        );
    }

    /// The third start failing the same way stops the app here, and the refusal still names the
    /// failure: it is not started again whatever the time is.
    #[test]
    fn the_third_identical_failure_stops_the_app() {
        let failures = Failures::default();
        for _ in 0..3 {
            let _ = failures.failed(
                "w1",
                "so.tilo.tube",
                "pkg",
                not_started(),
                "it ended (exit status: 2)".to_owned(),
                None,
                retry(),
            );
        }
        assert!(failures.stopped("w1", "so.tilo.tube"));
        let refusal = failures
            .waiting("w1", "so.tilo.tube", "pkg", |_| false, retry())
            .expect("a stopped app is refused");
        assert_eq!(
            refusal.again,
            Duration::from_secs(300),
            "until the cap looks"
        );
        assert_eq!(refusal.reason, "it ended (exit status: 2)");
    }

    /// A person opening or stopping the app forgets what this device kept of it: the next start is
    /// asked for from a clean slate.
    #[test]
    fn a_persons_open_forgets_the_failure() {
        let failures = Failures::default();
        for _ in 0..3 {
            let _ = failures.failed(
                "w1",
                "so.tilo.tube",
                "pkg",
                not_started(),
                "it ended (exit status: 2)".to_owned(),
                None,
                retry(),
            );
        }
        failures.forget("w1", "so.tilo.tube");
        assert!(!failures.stopped("w1", "so.tilo.tube"));
        assert!(
            failures
                .waiting("w1", "so.tilo.tube", "pkg", |_| false, retry())
                .is_none(),
            "a person's open may start it again at once"
        );
    }

    /// A connector that came up is a change: the failures of starting it are over, while a
    /// connection that came up and ended soon after is kept until it runs its span.
    #[test]
    fn a_connector_that_came_up_forgets_its_start_failures_only() {
        let failures = Failures::default();
        let _ = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            not_started(),
            "it ended (exit status: 2)".to_owned(),
            None,
            retry(),
        );
        failures.started("w1", "so.tilo.tube");
        assert!(
            failures
                .waiting("w1", "so.tilo.tube", "pkg", |_| false, retry())
                .is_none(),
            "the start failure is forgotten"
        );

        let _ = failures.failed(
            "w1",
            "so.tilo.tube",
            "pkg",
            Kind::EndedSoon,
            "it ended soon after it came up".to_owned(),
            None,
            retry(),
        );
        failures.started("w1", "so.tilo.tube");
        assert!(
            failures
                .waiting("w1", "so.tilo.tube", "pkg", |_| false, retry())
                .is_some(),
            "a connection that ended soon after it came up is still a failure"
        );
    }

    /// The row a person reads says the same kind of failure is one, whatever its words were, and
    /// moving it moves the watch the views read.
    #[test]
    fn the_row_says_the_failure_and_moves_with_it() {
        let failures = Failures::default();
        let moved = failures.watch();
        for _ in 0..3 {
            let _ = failures.failed(
                "w1",
                "so.tilo.tube",
                "pkg",
                not_started(),
                "it ended (exit status: 2)".to_owned(),
                None,
                retry(),
            );
        }
        assert_eq!(
            failures.stopped_rows(),
            vec![(
                "so.tilo.tube".to_owned(),
                "it ended (exit status: 2)".to_owned()
            )]
        );
        assert!(
            moved.has_changed().unwrap_or(false),
            "a view of the rows reads again when one stops"
        );
    }
}
