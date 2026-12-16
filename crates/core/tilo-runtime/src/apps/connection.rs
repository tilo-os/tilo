//! The apps' long-lived connections this device runs when it holds their lease
//! ([`tilo_workspace_service::work::Turn::Connection`]).
//!
//! An app says it keeps one in its signed manifest (`[entrypoint] connection = true`). The device
//! that holds the lease starts it the way the daemon starts any app with no window: a Rust app's
//! own process, launched and recognised by its exact launch record, here with no idle end; a
//! tilolang app's instance that shows nothing, with its origin's connector, which holds the
//! outside connection. Stopping it ends exactly that process, or that connector.

use std::time::{Duration, Instant};

use tilo_lock::MutexRecover as _;
use tilo_workspace_service::work::{HostConnections, StartRefusal};

use super::failures::Kind;
use super::{Apps, ConnectorError, Launched, Shows};

impl HostConnections for Apps {
    fn connections(&self) -> Vec<(String, Vec<String>)> {
        self.installed()
            .iter()
            .filter(|app| {
                app.manifest
                    .entrypoint
                    .as_ref()
                    .is_some_and(|entrypoint| entrypoint.connection)
            })
            .map(|app| {
                let needs = app.manifest.capabilities.required.clone();
                (app.app_id.to_string(), needs)
            })
            .collect()
    }

    fn installed(&self, app: &str) -> bool {
        self.installed()
            .iter()
            .any(|installed| installed.app_id == app)
    }

    /// The build of `app` installed here declares `capability`, so its launch here is given it.
    fn gives(&self, _: &str, app: &str, capability: &str) -> bool {
        self.declares(app, capability)
    }

    fn on_power(&self) -> bool {
        on_power()
    }

    fn start<'a>(
        &'a self,
        workspace: &'a str,
        app: &'a str,
        holder: &'a str,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), StartRefusal>> + Send + 'a>>
    {
        Box::pin(async move {
            // The installed package this start runs: a reinstall of it is another one, and mends
            // a failure the app stopped here.
            let package = self.package_of(app);
            if let Some(refusal) = self.failures.waiting(
                workspace,
                app,
                &package,
                crate::device::package_runs::runtime_installed,
                self.retry,
            ) {
                return Err(refusal);
            }
            // A runtime the app names and this device does not have is no failure time mends:
            // the app is reported with that reason, and nothing is started for it until the
            // runtime is installed or the app is reinstalled.
            if let Some(runtime) = self.missing_runtime(app) {
                let reason = self.needs_runtime(app).unwrap_or_default();
                return Err(self.failures.failed(
                    workspace,
                    app,
                    &package,
                    Kind::Refused(reason.clone()),
                    reason,
                    Some(runtime.as_str()),
                    self.retry,
                ));
            }
            match self.start_connection(app, workspace, holder).await {
                Ok(()) => Ok(()),
                // A failure this device keeps is waiting its turn: the start did not run, and the
                // refusal is no failure of its own. Anything else is one to keep.
                Err(Unstart::Waiting(refusal)) => Err(refusal),
                Err(Unstart::Failed { kind, reason }) => Err(self
                    .failures
                    .failed(workspace, app, &package, kind, reason, None, self.retry)),
            }
        })
    }

    fn runs(&self, workspace: &str, app: &str) -> bool {
        if crate::device::package_runs::runs_in_process(app) && !self.keeps_its_own_process(app) {
            if self.connectors.runs(app, workspace) {
                return true;
            }
            if self.connectors.has_ended(app, workspace) {
                return false;
            }
            return self.instances.no_view_running(app, workspace) > 0;
        }
        self.launched.no_window_running(app, workspace, None)
    }

    fn stop(&self, workspace: &str, app: &str) {
        // A person stopping the connection asks for it again from a clean slate.
        self.failures.forget(workspace, app);
        if crate::device::package_runs::runs_in_process(app) && !self.keeps_its_own_process(app) {
            self.connectors.stop(app, workspace);
            // The device no longer holds the connection: what it attested for the instance that
            // held it holds on its line no more.
            self.instances.close_held_lines(app, workspace);
            return;
        }
        self.launched.stop_no_window(app, workspace);
    }

    /// The tilolang package of `app` installed here, verified as its start verifies it, under
    /// what `workspace` refuses: what the device taking its connection roots its record through.
    fn package(
        &self,
        workspace: &str,
        app: &str,
    ) -> Option<tilo_workspace_service::tl_records::Package> {
        if !crate::device::package_runs::runs_in_process(app) {
            return None;
        }
        let verified = self.refused_publishers(workspace).and_then(|revoked| {
            crate::device::package_runs::verified_installed(workspace, app, &revoked)
        });
        match verified {
            Ok(verified) => Some(tilo_workspace_service::tl_records::Package::Installed(
                verified.module,
            )),
            Err(error) => {
                tracing::warn!(workspace, app, %error, "an installed app's package does not verify");
                None
            }
        }
    }

    fn ended(&self, workspace: &str, app: &str) -> Option<StartRefusal> {
        // An app that keeps its own process ended on its own: it is backed off by how long it
        // ran and what it said, as a connector is, rather than started again on every look.
        let ended = self
            .ended_soon
            .lock_recover()
            .remove(&(workspace.to_owned(), app.to_owned()));
        if let Some((ran, reason)) = ended {
            if ran >= self.retry.settled {
                self.failures.forget(workspace, app);
                return None;
            }
            let reason = if reason.is_empty() {
                format!("{app} ended right after it started")
            } else {
                reason
            };
            return Some(self.failures.failed(
                workspace,
                app,
                &self.package_of(app),
                Kind::EndedSoon,
                reason,
                None,
                self.retry,
            ));
        }
        let (reason, up) = self.connectors.ended(app, workspace)?;
        if up >= self.retry.settled {
            // It ran a connection's span: whatever failed before is over.
            self.failures.forget(workspace, app);
            return None;
        }
        // It ended soon after it came up, as a crash loop does: back it off like a failed start,
        // with its own last words as the reason.
        let package = self.package_of(app);
        Some(self.failures.failed(
            workspace,
            app,
            &package,
            Kind::EndedSoon,
            reason,
            None,
            self.retry,
        ))
    }
}

/// Why a connection's start is not running: a failure to keep, in its kind and words, or one this
/// device keeps already and is waiting out, which is no new failure at all.
enum Unstart {
    Failed { kind: Kind, reason: String },
    Waiting(StartRefusal),
}

impl Unstart {
    /// A start that did not run, in `reason`'s words: a refusal, never merged with another unless
    /// it says the same.
    fn refused(reason: String) -> Self {
        Self::Failed {
            kind: Kind::Refused(reason.clone()),
            reason,
        }
    }

    /// Why the connector of a connection it holds is not there.
    fn connector(error: ConnectorError) -> Self {
        match error {
            ConnectorError::Resting(refusal) => Self::Waiting(refusal),
            ConnectorError::Refused(reason) => Self::refused(reason),
            ConnectorError::Ended { kind, said } => Self::Failed { kind, reason: said },
        }
    }
}

impl Apps {
    /// The installed package a start of `app`'s connection runs, as its payload lives: a
    /// reinstall of it is another one, and mends a failure the app stopped here.
    pub(super) fn package_of(&self, app: &str) -> String {
        self.installed_with(app, |installed| {
            installed.payload_root.display().to_string()
        })
        .unwrap_or_default()
    }

    /// Start `app`'s connection in `workspace` on behalf of `holder`, the person who holds it:
    /// [`HostConnections::start`] once a failure the app stopped here is not in the way. What the
    /// connection reads and writes is decided by what they may and the app's grants together;
    /// the program never says whom it acts for, its launch does.
    ///
    /// A start it did not run is answered as [`Unstart::Waiting`], so the failure this device
    /// keeps is not counted again; one that failed is answered as [`Unstart::Failed`], with what
    /// kind of failure it was, for the caller to keep.
    async fn start_connection(
        &self,
        app: &str,
        workspace: &str,
        holder: &str,
    ) -> Result<(), Unstart> {
        if crate::device::package_runs::runs_in_process(app) && !self.keeps_its_own_process(app) {
            if self.instances.no_view_running(app, workspace) > 0 {
                return Ok(());
            }
            // A tilolang app's outside connection is its origin's connector.
            let names_an_origin = crate::device::package_runs::origin_of(app)
                .map_err(Unstart::refused)?
                .is_some();
            if !names_an_origin {
                return Err(Unstart::refused(format!(
                    "{app} says it keeps a connection, but its manifest names no outside service \
                     (`[entrypoint] origins`) to keep it to"
                )));
            }
            let origin = self
                .origin_connection(app, workspace)
                .map_err(Unstart::connector)?;
            let launch = self
                .attest_holder_launch(
                    &self.installed_app(app).map_err(Unstart::refused)?,
                    workspace,
                    holder,
                )
                .map_err(Unstart::refused)?;
            let held = tilo_actions::remote::Caller::launched(app)
                .acting_for(holder)
                .in_workspace(workspace)
                .attested(
                    launch.clone(),
                    self.open_line(&launch).map_err(Unstart::refused)?,
                );
            // The instance keeps the line while it runs; one that never started closes it here.
            return self
                .instances
                .start_with_no_view(app, workspace, origin, Some(&held))
                .map(drop)
                .map_err(Unstart::refused)
                .inspect_err(|_| self.lines().close(launch.statement().line));
        }
        if self.launched.no_window_running(app, workspace, None) {
            return Ok(());
        }
        self.start_watched(app, workspace, (Shows::Connection, None), Some(holder))
            .await
            .map(drop)
            .map_err(Unstart::refused)
    }

    /// Why this device cannot start `app` now: a runtime its signed manifest names that is not
    /// installed, which no retry mends and a person can act on.
    pub(super) fn needs_runtime(&self, app: &str) -> Option<String> {
        self.missing_runtime(app).map(|runtime| {
            // Where the check looked, as the launcher says it: a profile's own store
            // (`TILO_RUNTIME_BUNDLE_DIR` when it names one) and the image's.
            let version = runtime
                .split_once('/')
                .map_or(runtime.as_str(), |(_, version)| version);
            let looked = runtime_bundle::default_bundle_path(version)
                .map_or_else(|error| error.to_string(), |path| path.display().to_string());
            let image = runtime_bundle::system_bundle_path(version);
            format!(
                "{app} needs the runtime `{runtime}`, which is not installed (looked in {looked}, \
                 {}); installing or updating the app brings it",
                image.display()
            )
        })
    }

    /// The runtime the signed manifest of `app` names that this device does not have, or `None`
    /// when it has every one it names.
    pub(super) fn missing_runtime(&self, app: &str) -> Option<String> {
        let installed = self.installed_one(app)?;
        let package = &installed.manifest.package;
        let entrypoint = installed
            .manifest
            .entrypoint
            .as_ref()
            .and_then(|entrypoint| entrypoint.runtime.clone());
        package
            .runtime
            .iter()
            .chain(&package.required_runtimes)
            .chain(entrypoint.iter())
            .find(|runtime| !crate::device::package_runs::runtime_installed(runtime))
            .cloned()
    }

    /// Whether `app`'s held connection is its own process: a package that carries a program
    /// (`[entrypoint] script`) runs that program as the connection, beside the module its code
    /// runs from, where a tilolang app's connection is its origin's connector.
    pub(super) fn keeps_its_own_process(&self, app: &str) -> bool {
        self.installed_with(app, |installed| {
            installed
                .manifest
                .entrypoint
                .as_ref()
                .is_some_and(|entrypoint| entrypoint.script.is_some())
        })
        .unwrap_or(false)
    }
}

impl Launched {
    /// End every process this device started with no window for `app` in `workspace` on no
    /// record, each recognised by its launch record: the reaper that waits for it forgets it. One
    /// the app host started is ended through its host, which runs it as an account this daemon
    /// cannot signal.
    pub(super) fn stop_no_window(&self, app: &str, workspace: &str) {
        let mut pids: Vec<u32> = Vec::new();
        for (pid, record) in self.0.lock_recover().iter() {
            if !(record.no_window
                && record.app == app
                && record.workspace == workspace
                && record.record.is_none()
                && record.process.is(*pid))
            {
                continue;
            }
            match &record.process {
                #[cfg(target_os = "linux")]
                super::Pinned::Hosted { stop, .. } => {
                    tracing::info!(
                        app,
                        workspace,
                        pid,
                        "stopping an app's connection at its host"
                    );
                    stop.stop();
                }
                #[cfg(target_os = "linux")]
                super::Pinned::Pidfd(_) => {}
                super::Pinned::Started(_) => pids.push(*pid),
            }
        }
        // No app process runs with no window on Windows: only tilolang apps run there, in
        // their processes, whose connections are their connectors.
        #[cfg(windows)]
        drop(pids);
        #[cfg(unix)]
        for pid in pids {
            let Ok(raw) = libc::pid_t::try_from(pid) else {
                continue;
            };
            tracing::info!(app, workspace, pid, "stopping an app's connection");
            // SAFETY: `pid` is a child this daemon launched and has not reaped: its reaper still
            // waits for it, and its start time is the one recorded.
            unsafe {
                libc::kill(raw, libc::SIGTERM);
            }
        }
    }
}

/// How long a reading of the device's power stands.
const POWER_READ: Duration = Duration::from_secs(10);

/// Whether this device runs on external power, or has no battery to run on.
fn on_power() -> bool {
    static LAST: std::sync::Mutex<Option<(Instant, bool)>> = std::sync::Mutex::new(None);
    let mut last = LAST.lock_recover();
    if let Some((at, on)) = *last
        && at.elapsed() < POWER_READ
    {
        return on;
    }
    let on = read_power();
    *last = Some((Instant::now(), on));
    on
}

/// The power supplies the kernel reports, Linux's and Android's alike: on power while one of
/// mains or USB is online, or when the device has no battery at all.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn read_power() -> bool {
    let read = |path: std::path::PathBuf| {
        std::fs::read_to_string(path)
            .map(|text| text.trim().to_owned())
            .unwrap_or_default()
    };
    let Ok(supplies) = std::fs::read_dir("/sys/class/power_supply") else {
        return true;
    };
    let mut battery = false;
    for supply in supplies.flatten() {
        let path = supply.path();
        match read(path.join("type")).as_str() {
            "Battery" => battery = true,
            "Mains" | "USB" if read(path.join("online")) == "1" => return true,
            _ => {}
        }
    }
    !battery
}

/// What `pmset` says powers the Mac.
#[cfg(target_os = "macos")]
fn read_power() -> bool {
    match std::process::Command::new("/usr/bin/pmset")
        .args(["-g", "ps"])
        .output()
    {
        Ok(output) => !String::from_utf8_lossy(&output.stdout).contains("'Battery Power'"),
        Err(error) => {
            tracing::warn!(%error, "pmset did not say what powers this Mac, so it counts as on power");
            true
        }
    }
}

/// What Windows says powers this machine: on power while it reports AC power online, or cannot
/// tell, as a machine with no battery runs on power.
#[cfg(windows)]
fn read_power() -> bool {
    use windows_sys::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};

    let mut status = SYSTEM_POWER_STATUS::default();
    // SAFETY: a live output struct of the size the call writes.
    if unsafe { GetSystemPowerStatus(&raw mut status) } == 0 {
        tracing::warn!("Windows did not say what powers this machine, so it counts as on power");
        return true;
    }
    // 1 is mains, 0 is battery, 255 says it cannot tell: a machine it cannot tell about runs on
    // power, as one with no battery does.
    status.ACLineStatus != 0
}
