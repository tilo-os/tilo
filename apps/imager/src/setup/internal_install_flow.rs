//! Full Tilo installed beside the current system: a reviewed staging plan, then
//! the helper that carries it out.

use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use super::internal_cache::HeldReadSeek;
use super::internal_cache::coordinator::Cancellation;
use super::internal_download::SelectedManifest;
use super::model::HostOs;
use super::staging::DEFAULT_TARGET_BYTES;
use super::staging::helper::{self, Action, ComponentPaths, Outcome, Poll, Progress, Request};
use super::staging::probe::{self, Blocker, HostFacts};
use super::staging::record::{Record, ReleaseRef};
use crate::backend::ALIGN_BYTES;
use crate::backend::plan::{self, Basis, Plan, PlanError, Requirements, TargetBounds};
use crate::backend::staging::protocol::Step;
use hardware_report::SupportReport;
use tilo_lock::MutexRecover as _;

pub(super) const BUILD_ALLOW: Option<&str> = option_env!("TILO_IMAGER_INTERNAL_INSTALL");
pub(super) const RUNTIME_ALLOW_VAR: &str = "TILO_IMAGER_ALLOW_INTERNAL_INSTALL";

const GIB: u64 = 1 << 30;

#[derive(Clone)]
pub(crate) struct ReviewedFullOs {
    pub facts: HostFacts,
    pub plan: Plan,
    pub profile: crate::model::InstallProfile,
    /// The person's data comes over after first login, through the migration app; a
    /// review that asks for anything else is refused.
    pub deferred: bool,
}

#[cfg(all(test, unix))]
use super::staging::{PROVISIONAL_STAGING_ESP_BYTES, PROVISIONAL_STAGING_ROOT_BYTES};

#[must_use]
pub(super) fn install_allowed(build: Option<&str>, runtime: Option<&str>) -> bool {
    build == Some("1") || runtime == Some("1")
}

#[must_use]
pub(super) fn live_install_allowed() -> bool {
    install_allowed(
        BUILD_ALLOW,
        std::env::var(RUNTIME_ALLOW_VAR).ok().as_deref(),
    )
}

pub(super) trait HelperRun: Send {
    fn poll(&mut self) -> Poll;
}

impl HelperRun for helper::Running {
    fn poll(&mut self) -> Poll {
        helper::Running::poll(self)
    }
}

pub(super) use crate::backend::setup::native_host::HostCommand;

type ProbeFn = dyn Fn() -> HostFacts + Send + Sync;
type PlanFn = dyn Fn(&Basis, Requirements) -> Result<Plan, PlanError> + Send + Sync;
type BoundsFn = dyn Fn(&Basis, Requirements) -> Result<TargetBounds, PlanError> + Send + Sync;
type LaunchFn = dyn Fn(&Request) -> Result<Box<dyn HelperRun>, String> + Send + Sync;
type RecordsFn = dyn Fn() -> Vec<Record> + Send + Sync;
type PathsFn = dyn Fn(&SelectedManifest) -> Result<ComponentPaths, String> + Send + Sync;
type HostCommandFn = dyn Fn(HostCommand) -> Result<(), String> + Send + Sync;
type SupportFn = dyn Fn() -> SupportReport + Send + Sync;

#[derive(Clone)]
pub(super) struct StagingRuntime {
    pub(super) probe: Arc<ProbeFn>,
    /// How this computer's hardware is supported, read beside its facts for the full OS check.
    pub(super) support_report: Arc<SupportFn>,
    pub(super) compute: Arc<PlanFn>,
    pub(super) target_bounds: Arc<BoundsFn>,
    pub(super) launch: Arc<LaunchFn>,
    pub(super) pending_records: Arc<RecordsFn>,
    pub(super) component_paths: Arc<PathsFn>,
    pub(super) host_command: Arc<HostCommandFn>,
    pub(super) poll_interval: Duration,
}

impl StagingRuntime {
    pub(super) fn live() -> Self {
        Self {
            probe: Arc::new(probe::probe),
            support_report: Arc::new(SupportReport::probe),
            compute: Arc::new(plan::compute),
            target_bounds: Arc::new(plan::target_bounds),
            launch: Arc::new(|request| {
                helper::launch(request).map(|running| Box::new(running) as Box<dyn HelperRun>)
            }),
            pending_records: Arc::new(helper::pending_records),
            component_paths: Arc::new(live_component_paths),
            host_command: Arc::new(live_host_command),
            poll_interval: Duration::from_millis(200),
        }
    }
}

#[cfg(not(test))]
fn live_component_paths(selected: &SelectedManifest) -> Result<ComponentPaths, String> {
    let mut esp = None;
    let mut root = None;
    for index in 0..2 {
        let component = selected
            .bundle()
            .component(index)
            .ok_or("The verified download is missing a component.")?;
        let path = super::internal_cache::final_component_path(selected, index)?
            .to_str()
            .ok_or("The verified download path is not valid Unicode.")?
            .to_string();
        match component.role {
            "staging-esp" => esp = Some(path),
            "staging-root" => root = Some(path),
            _ => return Err("The verified download has an unknown component.".into()),
        }
    }
    Ok(ComponentPaths {
        staging_esp: esp.ok_or("The verified download has no installer boot image.")?,
        staging_root: root.ok_or("The verified download has no installer system image.")?,
    })
}

#[cfg(test)]
fn live_component_paths(_: &SelectedManifest) -> Result<ComponentPaths, String> {
    Err("Verified download paths are unavailable in this build.".into())
}

#[derive(Clone)]
struct Intent {
    profile: serde_json::Map<String, serde_json::Value>,
    operation_id: String,
    plan: Plan,
    plan_sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Failure {
    pub(super) code: Option<String>,
    pub(super) detail: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum RunState {
    #[default]
    Idle,
    Running {
        action: Action,
        progress: Option<Progress>,
    },
    Succeeded {
        action: Action,
    },
    Failed {
        action: Action,
        failure: Failure,
    },
}

/// The next step for an operation already on disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Recovery {
    Continue,
    RetryBoot,
    RemoveOnly,
    FinishRemoval,
    Damaged,
}

impl Recovery {
    pub(super) fn message(self) -> &'static str {
        match self {
            Self::Continue => "imager-setup-internal-resume",
            Self::RetryBoot => "imager-setup-internal-resume-staged",
            Self::FinishRemoval => "imager-setup-internal-resume-removing",
            Self::Damaged => "imager-setup-internal-resume-damaged",
            Self::RemoveOnly => "imager-setup-internal-resume-remove-only",
        }
    }
}

#[derive(Default)]
struct RunShared {
    intent: Option<Intent>,
    state: RunState,
    revision: u64,
    requirements: Option<(u64, u64)>,
}

#[derive(Clone)]
pub(super) struct StagingLink {
    runtime: StagingRuntime,
    shared: Arc<Mutex<RunShared>>,
}

impl StagingLink {
    fn lock(&self) -> MutexGuard<'_, RunShared> {
        self.shared.lock_recover()
    }

    fn set_state(&self, state: RunState) {
        let mut shared = self.lock();
        if shared.state != state {
            shared.state = state;
            shared.revision = shared.revision.wrapping_add(1);
        }
    }

    fn finish(&self, action: Action, outcome: &Outcome) {
        self.set_state(if outcome.ok {
            RunState::Succeeded { action }
        } else {
            RunState::Failed {
                action,
                failure: Failure {
                    code: outcome.code.clone(),
                    detail: outcome.message.clone().unwrap_or_default(),
                },
            }
        });
    }

    fn progress(&self, action: Action, progress: Progress) {
        self.set_state(RunState::Running {
            action,
            progress: Some(progress),
        });
    }
}

fn refusal(code: &str, message: impl Into<String>) -> Outcome {
    Outcome {
        ok: false,
        code: Some(code.into()),
        message: Some(message.into()),
    }
}

fn drive(link: &StagingLink, request: &Request, cancelled: &dyn Fn() -> bool) -> Outcome {
    let mut running = match (link.runtime.launch)(request) {
        Ok(running) => running,
        Err(error) => return refusal("launch-failed", error),
    };
    loop {
        let Poll { latest, outcome } = running.poll();
        if let Some(progress) = latest {
            link.progress(request.action, progress);
        }
        if let Some(outcome) = outcome {
            return outcome;
        }
        if cancelled() {
            return refusal(
                "interrupted",
                "Setup stopped watching the installer helper before it finished.",
            );
        }
        std::thread::sleep(link.runtime.poll_interval);
    }
}

fn partition_bytes(plan: &Plan, first_lba: u64, last_lba: u64) -> u64 {
    last_lba
        .saturating_sub(first_lba)
        .saturating_add(1)
        .saturating_mul(plan.basis.disk.sector_bytes)
}

fn stage_request(
    link: &StagingLink,
    selected: &SelectedManifest,
    intent: Intent,
    manifest_dir: &Path,
) -> Result<Request, Outcome> {
    let bundle = super::internal_bundle::BundleFacts::from(selected.bundle());
    let esp_min = bundle.esp.minimum_partition_bytes;
    let root_min = bundle.root.minimum_partition_bytes;
    link.lock().requirements = Some((esp_min, root_min));
    let reviewed = intent.plan;
    let aligned = |bytes: u64| bytes.div_ceil(ALIGN_BYTES) * ALIGN_BYTES;
    let esp_bytes = partition_bytes(
        &reviewed,
        reviewed.staging_esp.first_lba,
        reviewed.staging_esp.last_lba,
    );
    let root_bytes = partition_bytes(
        &reviewed,
        reviewed.staging_root.first_lba,
        reviewed.staging_root.last_lba,
    );
    if esp_bytes < aligned(esp_min) || root_bytes < aligned(root_min) {
        return Err(refusal(
            "plan-stale",
            "The verified download needs more installer space than the reviewed plan holds.",
        ));
    }
    // A download-only catalog can still start from a provisional review.
    // Only accept a replan that preserves the chosen Tilo size and takes
    // no more space from the existing system than the person approved.
    let (plan, plan_sha256) = if esp_bytes == aligned(esp_min) && root_bytes == aligned(root_min) {
        (reviewed, intent.plan_sha256)
    } else {
        let sector = reviewed.basis.disk.sector_bytes;
        let stale = || {
            refusal(
                "plan-stale",
                "The verified download changes the reviewed plan.",
            )
        };
        let replanned = (link.runtime.compute)(
            &reviewed.basis,
            bundle.requirements(reviewed.target_extent.lbas() * sector),
        )
        .map(|p| plan::with_loader_path(p, &reviewed.boot_entry.loader_path.replace('\\', "/")))
        .map_err(|_| stale())?;
        let kept = |p: &Plan| p.shrink.as_ref().map_or(u64::MAX, |s| s.to_bytes);
        if kept(&replanned) < kept(&reviewed)
            || replanned.target_extent.lbas() != reviewed.target_extent.lbas()
        {
            return Err(stale());
        }
        let digest = replanned
            .digest()
            .map_err(|error| refusal("plan-digest", error.to_string()))?;
        (replanned, digest)
    };
    let component_paths =
        (link.runtime.component_paths)(selected).map_err(|error| refusal("paths", error))?;
    let manifest_path = manifest_dir.join("manifest.json");
    std::fs::write(&manifest_path, selected.bytes()).map_err(|error| {
        refusal(
            "manifest",
            format!("The manifest could not be saved: {error}"),
        )
    })?;
    Ok(Request {
        schema: 1,
        operation_id: intent.operation_id,
        action: Action::Stage,
        release: ReleaseRef {
            release_id: bundle.release_id,
            manifest_sha256: selected.manifest_sha256().into(),
            architecture: bundle.architecture,
        },
        manifest_path: manifest_path
            .to_str()
            .ok_or_else(|| refusal("manifest", "The manifest path is not valid Unicode."))?
            .into(),
        component_paths,
        plan,
        plan_sha256,
        profile: intent.profile,
        install_plan: None,
        token_file: None,
        development_layers: None,
        medium_layers: None,
    })
}

pub(super) fn staging_consumer(
    link: StagingLink,
) -> impl FnMut(
    &SelectedManifest,
    &Cancellation<'_>,
    &mut dyn HeldReadSeek,
    &mut dyn HeldReadSeek,
) -> Result<(), String>
+ Send
+ 'static {
    move |selected, cancel, _, _| {
        let Some(intent) = link.lock().intent.take() else {
            let outcome = refusal("no-plan", "No reviewed installation plan was waiting.");
            link.finish(Action::Stage, &outcome);
            return Err(outcome.message.unwrap_or_default());
        };
        let manifest_dir = tempfile::Builder::new()
            .prefix("tilo-staging-")
            .tempdir()
            .map_err(|error| error.to_string());
        let outcome = match manifest_dir {
            Err(error) => refusal("manifest", error),
            Ok(dir) => match stage_request(&link, selected, intent, dir.path()) {
                Err(outcome) => outcome,
                Ok(request) => drive(&link, &request, &|| cancel.is_cancelled()),
            },
        };
        link.finish(Action::Stage, &outcome);
        if outcome.ok {
            Ok(())
        } else {
            Err(outcome
                .message
                .or(outcome.code)
                .unwrap_or_else(|| "The installer helper refused.".into()))
        }
    }
}

/// A fresh RFC 4122 version 4 identifier. Not a secret: it names one
/// operation's record, and the helper refuses to reuse a finished one.
fn new_operation_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Readiness {
    NotEnabled,
    Checking,
    NoRelease,
    Unsupported(Vec<Blocker>),
    Ready,
}

/// A task for a background thread; the view's worker launcher runs it.
pub(super) type Task = Box<dyn FnOnce() + Send + 'static>;

pub(super) struct InternalInstall {
    profile: serde_json::Map<String, serde_json::Value>,
    link: StagingLink,
    check: bool,
    host: HostOs,
    readiness: Readiness,
    facts: Option<HostFacts>,
    pending: Vec<Record>,
    target_gib: tilo_ui_base::LocalState<f64>,
    target_bytes: u64,
    minimum_target_bytes: u64,
    bounds: Option<Result<TargetBounds, PlanError>>,
    plan: Option<Result<Plan, PlanError>>,
    seen_revision: u64,
    state: RunState,
    probing: bool,
    reprobe_due: bool,
    restart_deferred: bool,
}

impl InternalInstall {
    pub(super) fn new(runtime: StagingRuntime, check: bool, host: HostOs) -> Self {
        Self {
            profile: serde_json::Map::new(),
            link: StagingLink {
                runtime,
                shared: Arc::new(Mutex::new(RunShared::default())),
            },
            check,
            host,
            readiness: if check {
                Readiness::Checking
            } else {
                Readiness::NotEnabled
            },
            facts: None,
            pending: Vec::new(),
            target_gib: tilo_ui_base::LocalState::new((DEFAULT_TARGET_BYTES / GIB) as f64),
            target_bytes: DEFAULT_TARGET_BYTES,
            minimum_target_bytes: crate::backend::MIN_TARGET_BYTES,
            bounds: None,
            plan: None,
            seen_revision: 0,
            state: RunState::Idle,
            probing: false,
            reprobe_due: false,
            restart_deferred: false,
        }
    }

    #[cfg(test)]
    pub(super) fn guarded(host: HostOs) -> Self {
        Self::new(StagingRuntime::live(), false, host)
    }

    pub(super) fn link(&self) -> StagingLink {
        self.link.clone()
    }

    pub(super) fn runtime(&self) -> &StagingRuntime {
        &self.link.runtime
    }

    pub(super) fn check(&self) -> bool {
        self.check
    }

    pub(super) fn host(&self) -> HostOs {
        self.host
    }

    pub(super) fn probe_task(
        &mut self,
    ) -> Option<impl FnOnce() -> (HostFacts, Vec<Record>) + Send + 'static> {
        if !self.check || self.probing {
            return None;
        }
        self.probing = true;
        self.readiness = Readiness::Checking;
        let runtime = self.link.runtime.clone();
        Some(move || ((runtime.probe)(), (runtime.pending_records)()))
    }

    pub(super) fn probe_failed(&mut self) {
        self.pending.clear();
        self.probing = false;
        self.readiness = Readiness::Unsupported(vec![Blocker::DiskUnsupported]);
    }

    pub(super) fn is_probing(&self) -> bool {
        self.probing
    }

    pub(super) fn accept_probe(
        &mut self,
        facts: HostFacts,
        records: Vec<Record>,
        has_release: bool,
    ) {
        self.probing = false;
        self.readiness = if !self.check {
            Readiness::NotEnabled
        } else if !has_release {
            Readiness::NoRelease
        } else if facts.offers_full_os() {
            Readiness::Ready
        } else {
            Readiness::Unsupported(
                facts
                    .blockers
                    .iter()
                    .copied()
                    .filter(|blocker| !blocker.has_remedy())
                    .collect(),
            )
        };
        self.facts = Some(facts);
        self.pending = records;
        self.recompute();
    }

    pub(super) fn readiness(&self) -> &Readiness {
        &self.readiness
    }

    pub(super) fn offers_full_os(&self) -> bool {
        self.readiness == Readiness::Ready
    }

    pub(super) fn blockers(&self) -> &[Blocker] {
        self.facts.as_ref().map_or(&[], |facts| &facts.blockers)
    }

    pub(super) fn pending(&self) -> Option<&Record> {
        self.pending.first()
    }

    pub(super) fn recovery(&self) -> Option<(&Record, Recovery)> {
        let record = self.pending()?;
        if self.can_restart() {
            return None;
        }
        let next = if record.removal_started() {
            Recovery::FinishRemoval
        } else if matches!(&self.state, RunState::Failed { action: Action::Arm, failure }
            if failure.code.as_deref() == Some("digest-mismatch"))
        {
            // Arm uses only the staged partitions. Another download cannot
            // repair them and retrying the boot choice would fail again.
            Recovery::Damaged
        } else if !self.offers_full_os() {
            Recovery::RemoveOnly
        } else if record.armable_bundle().is_some() {
            Recovery::RetryBoot
        } else {
            Recovery::Continue
        };
        Some((record, next))
    }

    fn requirements(&self, target_bytes: u64) -> Requirements {
        let Some((esp, root)) = self.link.lock().requirements else {
            return super::staging::planning_requirements(target_bytes);
        };
        Requirements {
            staging_esp_bytes: esp,
            staging_root_bytes: root,
            target_bytes,
        }
    }

    pub(super) fn bounds_gib(&self) -> Option<(u64, u64)> {
        let Some(Ok(bounds)) = &self.bounds else {
            return None;
        };
        let min = bounds.min_bytes.div_ceil(GIB);
        let max = bounds.max_bytes / GIB;
        (min <= max).then_some((min, max))
    }

    fn recompute(&mut self) {
        let Some(basis) = self.facts.as_ref().and_then(|facts| facts.basis.clone()) else {
            self.bounds = None;
            self.plan = None;
            return;
        };
        self.bounds = Some(
            (self.link.runtime.target_bounds)(&basis, self.requirements(0)).and_then(
                |mut bounds| {
                    bounds.min_bytes = bounds.min_bytes.max(self.minimum_target_bytes);
                    if bounds.min_bytes > bounds.max_bytes {
                        return Err(PlanError::InsufficientSpace {
                            needed_bytes: bounds.min_bytes,
                            available_bytes: bounds.max_bytes,
                        });
                    }
                    Ok(bounds)
                },
            ),
        );
        if let Some(Err(error)) = &self.bounds {
            self.plan = Some(Err(error.clone()));
            return;
        }
        if let Some((min, max)) = self.bounds_gib() {
            let gib = (self.target_bytes / GIB).clamp(min, max);
            self.target_bytes = gib * GIB;
            self.target_gib.set(gib as f64);
        }
        self.plan = Some(if self.target_bytes < self.minimum_target_bytes {
            Err(PlanError::InsufficientSpace {
                needed_bytes: self.minimum_target_bytes,
                available_bytes: self.target_bytes,
            })
        } else {
            (self.link.runtime.compute)(&basis, self.requirements(self.target_bytes))
        });
    }

    pub(super) fn target_state(&self) -> &tilo_ui_base::LocalState<f64> {
        &self.target_gib
    }

    pub(super) fn target_bytes(&self) -> u64 {
        self.target_bytes
    }

    pub(super) fn set_target_gib(&mut self, gib: u64) -> Result<(), String> {
        let (min, max) = self
            .bounds_gib()
            .ok_or_else(|| super::strings::t("imager-setup-internal-error-no-plan"))?;
        if !(min..=max).contains(&gib) {
            return Err(super::strings::t_args(
                "imager-setup-internal-error-size-range",
                &[("min", min.into()), ("max", max.into())],
            ));
        }
        self.target_gib.set(gib as f64);
        if self.target_bytes != gib * GIB {
            self.target_bytes = gib * GIB;
            self.recompute();
        }
        Ok(())
    }

    pub(super) fn plan(&self) -> Option<&Result<Plan, PlanError>> {
        self.plan.as_ref()
    }

    pub(super) fn reviewed_digest(&self) -> Result<Option<String>, String> {
        if let Some(record) = self.pending() {
            return Ok(Some(record.plan_sha256.clone()));
        }
        match &self.plan {
            Some(Ok(plan)) => plan.digest().map(Some).map_err(|error| error.to_string()),
            _ => Ok(None),
        }
    }

    pub(super) fn run_state(&self) -> &RunState {
        &self.state
    }

    pub(super) fn is_running(&self) -> bool {
        matches!(self.state, RunState::Running { .. })
    }

    pub(super) fn install_blocker(&self, download_ready: bool) -> Result<(), String> {
        let t = super::strings::t;
        if !self.offers_full_os() {
            return Err(t("imager-setup-internal-error-unavailable"));
        }
        if self.is_running() {
            return Err(t("imager-setup-internal-error-running"));
        }
        if self.can_restart() {
            return Err(t("imager-setup-internal-error-staged"));
        }
        let continuing = match self.recovery() {
            Some((_, Recovery::Continue)) => true,
            Some((_, next)) => return Err(t(next.message())),
            None => false,
        };
        if self
            .blockers()
            .iter()
            .any(|blocker| !(continuing && *blocker == Blocker::PendingOperation))
        {
            return Err(t("imager-setup-internal-error-blocked"));
        }
        if !continuing && !matches!(self.plan, Some(Ok(_))) {
            return Err(t("imager-setup-internal-error-no-plan"));
        }
        if !download_ready {
            return Err(t("imager-setup-internal-error-download"));
        }
        Ok(())
    }

    pub(super) fn adopt_reviewed(
        &mut self,
        reviewed: ReviewedFullOs,
        has_release: bool,
    ) -> Result<(), String> {
        let refused = || super::strings::t("imager-setup-internal-error-plan-changed");
        if self.is_running() || self.pending().is_some() || self.is_probing() {
            return Err(refused());
        }
        let profile = super::staging::handoff::profile_from_install(&reviewed.profile)?;
        if !reviewed.profile.user.password.is_empty()
            || !reviewed.profile.encryption_passphrase.is_empty()
            || reviewed.facts.basis.as_ref() != Some(&reviewed.plan.basis)
            || !reviewed.deferred
        {
            return Err(refused());
        }
        let bytes = reviewed
            .plan
            .target_extent
            .lbas()
            .checked_mul(reviewed.plan.basis.disk.sector_bytes)
            .ok_or_else(refused)?;
        let minimum = crate::backend::MIN_TARGET_BYTES;
        if bytes < minimum || !bytes.is_multiple_of(GIB) {
            return Err(refused());
        }
        let mut canonical =
            (self.link.runtime.compute)(&reviewed.plan.basis, self.requirements(bytes))
                .map_err(|_| refused())?;
        canonical
            .staging_esp
            .partition_guid
            .clone_from(&reviewed.plan.staging_esp.partition_guid);
        canonical
            .staging_root
            .partition_guid
            .clone_from(&reviewed.plan.staging_root.partition_guid);
        if canonical != reviewed.plan {
            return Err(refused());
        }
        if !self.check || !has_release || !reviewed.facts.offers_full_os() {
            return Err(super::strings::t("imager-setup-internal-error-unavailable"));
        }
        self.target_bytes = bytes;
        self.minimum_target_bytes = minimum;
        self.profile = profile;
        self.accept_probe(reviewed.facts, Vec::new(), has_release);
        self.plan = Some(Ok(reviewed.plan));
        Ok(())
    }

    pub(super) fn begin_stage(
        &mut self,
        reviewed: &str,
        download_ready: bool,
    ) -> Result<(), String> {
        self.install_blocker(download_ready)?;
        if self.reviewed_digest()?.as_deref() != Some(reviewed) {
            return Err(super::strings::t(
                "imager-setup-internal-error-plan-changed",
            ));
        }
        let intent = if let Some(record) = self.pending() {
            Intent {
                profile: record.profile.clone(),
                operation_id: record.operation_id.clone(),
                plan: record.plan.clone(),
                plan_sha256: record.plan_sha256.clone(),
            }
        } else {
            let Some(Ok(plan)) = &self.plan else {
                return Err(super::strings::t("imager-setup-internal-error-no-plan"));
            };
            Intent {
                profile: self.profile.clone(),
                operation_id: new_operation_id(),
                plan: plan.clone(),
                plan_sha256: plan.digest().map_err(|error| error.to_string())?,
            }
        };
        self.link.lock().intent = Some(intent);
        self.link.set_state(RunState::Running {
            action: Action::Stage,
            progress: None,
        });
        self.restart_deferred = false;
        self.poll();
        Ok(())
    }

    pub(super) fn abort_stage(&mut self, code: &str, detail: String) {
        self.link.lock().intent = None;
        if matches!(
            self.link.lock().state,
            RunState::Running {
                action: Action::Stage,
                ..
            }
        ) {
            self.link.set_state(RunState::Failed {
                action: Action::Stage,
                failure: Failure {
                    code: Some(code.into()),
                    detail,
                },
            });
        }
        self.poll();
    }

    pub(super) fn helper_task(&mut self, action: Action, operation: &str) -> Result<Task, String> {
        let record = self
            .pending()
            .cloned()
            .ok_or_else(|| super::strings::t("imager-setup-internal-error-no-pending"))?;
        if record.operation_id != operation {
            return Err(super::strings::t(
                "imager-setup-internal-error-pending-changed",
            ));
        }
        if self.is_running() {
            return Err(super::strings::t("imager-setup-internal-error-running"));
        }
        let request = Request {
            schema: 1,
            operation_id: record.operation_id,
            action,
            release: record.release,
            manifest_path: String::new(),
            component_paths: ComponentPaths {
                staging_esp: String::new(),
                staging_root: String::new(),
            },
            plan: record.plan,
            plan_sha256: record.plan_sha256,
            profile: serde_json::Map::new(),
            install_plan: None,
            token_file: None,
            development_layers: None,
            medium_layers: None,
        };
        self.link.set_state(RunState::Running {
            action,
            progress: None,
        });
        self.restart_deferred = false;
        self.poll();
        let link = self.link();
        Ok(Box::new(move || {
            let outcome = drive(&link, &request, &|| false);
            link.finish(action, &outcome);
        }))
    }

    pub(super) fn helper_task_failed(&mut self, action: Action, detail: String) {
        self.link.set_state(RunState::Failed {
            action,
            failure: Failure {
                code: Some("launch-failed".into()),
                detail,
            },
        });
        self.poll();
    }

    pub(super) fn can_restart(&self) -> bool {
        matches!(
            self.state,
            RunState::Succeeded {
                action: Action::Stage | Action::Arm
            }
        )
    }

    pub(super) fn restart_deferred(&self) -> bool {
        self.restart_deferred
    }

    pub(super) fn defer_restart(&mut self) -> Result<(), String> {
        if !self.can_restart() {
            return Err(super::strings::t("imager-setup-internal-error-no-restart"));
        }
        self.restart_deferred = true;
        Ok(())
    }

    // A host change is useful only if this release can actually use the disk.
    // During a recheck the previous probe's facts are still stored.
    pub(super) fn can_prepare_host(&self) -> bool {
        self.offers_full_os()
            && !self.is_running()
            && (self.pending().is_some() || matches!(self.plan(), Some(Ok(_))))
    }

    pub(super) fn remedy(&self, blocker: Blocker) -> Option<HostCommand> {
        if !self.can_prepare_host() {
            return None;
        }
        match blocker {
            Blocker::SecureBootOn => Some(HostCommand::FirmwareSettings {
                suspend_bitlocker: self.host == HostOs::Windows
                    && self
                        .facts
                        .as_ref()
                        .is_some_and(|facts| facts.bitlocker_protected),
            }),
            Blocker::Hibernation if self.host == HostOs::Windows => {
                Some(HostCommand::DisableFastStartup)
            }
            _ => None,
        }
    }

    pub(super) fn command_available(&self, command: HostCommand) -> bool {
        match command {
            HostCommand::Restart => self.can_restart(),
            HostCommand::FirmwareSettings { .. } => self.blockers().iter().any(|blocker| {
                self.remedy(*blocker)
                    .is_some_and(|remedy| remedy == command)
            }),
            HostCommand::DisableFastStartup => {
                self.remedy(Blocker::Hibernation) == Some(command)
                    && self.blockers().contains(&Blocker::Hibernation)
            }
        }
    }

    pub(super) fn firmware_command(&self) -> Option<HostCommand> {
        self.remedy(Blocker::SecureBootOn)
            .filter(|command| self.command_available(*command))
    }

    pub(super) fn poll(&mut self) -> bool {
        let mut changed = false;
        let (revision, state) = {
            let shared = self.link.lock();
            (shared.revision, shared.state.clone())
        };
        if revision != self.seen_revision {
            self.seen_revision = revision;
            // Even an unsuccessful helper may have written a checkpoint.
            // Read the disk and operation again before offering recovery.
            self.reprobe_due |= state != self.state
                && matches!(
                    state,
                    RunState::Failed { .. }
                        | RunState::Succeeded {
                            action: Action::Remove
                        }
                );
            self.state = state;
            changed = true;
        }
        let gib = self.target_gib.get();
        if gib.is_finite() && gib >= 0.0 {
            let rounded = gib.round() as u64;
            if rounded * GIB != self.target_bytes {
                if let Some((min, max)) = self.bounds_gib() {
                    self.target_bytes = rounded.clamp(min, max) * GIB;
                    self.recompute();
                    changed = true;
                }
            }
        }
        changed
    }

    pub(super) fn take_reprobe(&mut self) -> bool {
        std::mem::take(&mut self.reprobe_due)
    }
}

#[must_use]
pub(super) fn blocker_key(blocker: Blocker) -> &'static str {
    match blocker {
        Blocker::NotUefi => "not-uefi",
        Blocker::SecureBootOn => "secure-boot-on",
        Blocker::BitlockerLocked => "bitlocker-locked",
        Blocker::NotGpt => "not-gpt",
        Blocker::DiskUnsupported => "disk-unsupported",
        Blocker::Hibernation => "hibernation",
        Blocker::InsufficientSpace => "insufficient-space",
        Blocker::OnBattery => "on-battery",
        Blocker::PendingOperation => "pending-operation",
        Blocker::ArchMismatch => "arch-mismatch",
    }
}

pub(super) fn plan_error(error: &PlanError) -> String {
    use super::strings::t_args;
    use tilo_ui_base::format::{Formats, Units};
    match error {
        PlanError::InsufficientSpace {
            needed_bytes,
            available_bytes,
        } => {
            let format = Formats::current();
            let needed = format.sized_up(*needed_bytes, Units::Binary);
            let available = format.sized_down(*available_bytes, Units::Binary);
            t_args(
                "imager-setup-internal-plan-error-space",
                &[("needed", needed.into()), ("available", available.into())],
            )
        }
        PlanError::Unsupported(detail) => t_args(
            "imager-setup-internal-plan-error-other",
            &[("detail", detail.as_str().into())],
        ),
    }
}

#[must_use]
pub(super) fn blocker_text(blocker: Blocker, host: HostOs) -> String {
    super::strings::t_args(
        &format!("imager-setup-internal-blocker-{}", blocker_key(blocker)),
        &[("host", host_arg(host).into())],
    )
}

#[must_use]
pub(super) fn host_arg(host: HostOs) -> &'static str {
    match host {
        HostOs::Windows => "windows",
        HostOs::Linux => "linux",
        HostOs::Other => "other",
    }
}

#[must_use]
pub(super) fn step_key(step: Step) -> &'static str {
    match step {
        Step::Shrink => "shrink",
        Step::CreateEsp => "create-esp",
        Step::CreateRoot => "create-root",
        Step::WriteEsp => "write-esp",
        Step::WriteRoot => "write-root",
        Step::Verify => "verify",
        Step::Handoff => "handoff",
        Step::BootEntry => "boot-entry",
        Step::BootNext => "boot-next",
        Step::RemoveBootNext => "remove-boot-next",
        Step::RemoveBootEntry => "remove-boot-entry",
        Step::RemoveRoot => "remove-root",
        Step::RemoveEsp => "remove-esp",
        Step::RestoreShrink => "restore-shrink",
    }
}

#[must_use]
pub(super) fn failure_text(failure: &Failure, host: HostOs) -> String {
    let key = match failure.code.as_deref() {
        Some("plan-stale") => "imager-setup-internal-failure-plan-stale",
        Some("boot-next-busy") => "imager-setup-internal-failure-boot-next-busy",
        Some("digest-mismatch") => "imager-setup-internal-failure-digest-mismatch",
        Some("launch-failed") => "imager-setup-internal-failure-launch",
        Some("interrupted") => "imager-setup-internal-failure-interrupted",
        _ => "imager-setup-internal-failure-generic",
    };
    super::strings::t_args(
        key,
        &[
            ("detail", failure.detail.as_str().into()),
            ("host", host_arg(host).into()),
        ],
    )
}

#[must_use]
pub(super) fn staging_bytes(plan: &Plan) -> u64 {
    partition_bytes(plan, plan.staging_esp.first_lba, plan.staging_esp.last_lba).saturating_add(
        partition_bytes(
            plan,
            plan.staging_root.first_lba,
            plan.staging_root.last_lba,
        ),
    )
}

#[must_use]
pub(super) fn target_extent_bytes(plan: &Plan) -> u64 {
    partition_bytes(
        plan,
        plan.target_extent.first_lba,
        plan.target_extent.last_lba,
    )
}

fn live_host_command(command: HostCommand) -> Result<(), String> {
    crate::backend::setup::native_host::run(command)
}

#[cfg(test)]
pub(super) mod fixture {
    use super::{GIB, HostFacts, Plan, PlanError, Requirements, TargetBounds};
    use crate::backend::plan::{Basis, BootEntry, Extent, FirmwareFacts, Shrink, StagedPartition};
    use crate::backend::platform::{Disk, SystemVolume};
    use crate::backend::{BOOT_ENTRY_DESCRIPTION, MIN_TARGET_BYTES};
    use crate::setup::staging::probe::Blocker;

    pub(in crate::setup) fn basis() -> Basis {
        Basis {
            linux_btrfs_volume: None,
            disk: Disk {
                id: "0".into(),
                guid: "11111111-2222-4333-8444-555555555555".into(),
                size_bytes: 512 * GIB,
                sector_bytes: 512,
                first_usable_lba: 34,
                last_usable_lba: 512 * GIB / 512 - 34,
                partitions: Vec::new(),
            },
            system_volume: Some(SystemVolume {
                partition_guid: "aaaaaaaa-bbbb-4ccc-8ddd-eeeeeeeeeeee".into(),
                size_bytes: 400 * GIB,
                supported_min_bytes: 120 * GIB,
                used_bytes: 100 * GIB,
            }),
            firmware: FirmwareFacts {
                uefi: true,
                secure_boot: false,
                boot_current: Some("0001".into()),
                boot_order: vec!["0001".into(), "0000".into()],
                boot_next: None,
            },
        }
    }

    pub(in crate::setup) fn facts(blockers: Vec<Blocker>) -> HostFacts {
        HostFacts {
            basis: Some(basis()),
            bitlocker_protected: false,
            blockers,
        }
    }

    const SECTOR: u64 = 512;

    fn lbas(bytes: u64) -> u64 {
        bytes / SECTOR
    }

    pub(in crate::setup) fn fake_plan(
        basis: &Basis,
        requirements: Requirements,
    ) -> Result<Plan, PlanError> {
        let volume = basis.system_volume.as_ref().unwrap();
        let need = requirements.staging_esp_bytes
            + requirements.staging_root_bytes
            + requirements.target_bytes;
        if need > volume.size_bytes - volume.supported_min_bytes {
            return Err(PlanError::InsufficientSpace {
                needed_bytes: need,
                available_bytes: volume.size_bytes - volume.supported_min_bytes,
            });
        }
        let start = lbas(GIB) + lbas(volume.size_bytes - need);
        let target_last = start + lbas(requirements.target_bytes) - 1;
        let esp_last = target_last + lbas(requirements.staging_esp_bytes);
        let root_last = esp_last + lbas(requirements.staging_root_bytes);
        Ok(Plan {
            basis: basis.clone(),
            shrink: Some(Shrink {
                partition_guid: volume.partition_guid.clone(),
                from_bytes: volume.size_bytes,
                to_bytes: volume.size_bytes - need,
            }),
            target_extent: Extent {
                first_lba: start,
                last_lba: target_last,
            },
            staging_esp: StagedPartition {
                first_lba: target_last + 1,
                last_lba: esp_last,
                partition_guid: None,
            },
            staging_root: StagedPartition {
                first_lba: esp_last + 1,
                last_lba: root_last,
                partition_guid: None,
            },
            boot_entry: BootEntry {
                description: BOOT_ENTRY_DESCRIPTION.into(),
                loader_path: "\\EFI\\BOOT\\BOOTX64.EFI".into(),
            },
        })
    }

    pub(in crate::setup) fn fake_bounds(
        basis: &Basis,
        requirements: Requirements,
    ) -> Result<TargetBounds, PlanError> {
        let volume = basis.system_volume.as_ref().unwrap();
        Ok(TargetBounds {
            min_bytes: MIN_TARGET_BYTES,
            without_resize_bytes: 0,
            max_bytes: volume.size_bytes
                - volume.supported_min_bytes
                - requirements.staging_esp_bytes
                - requirements.staging_root_bytes,
        })
    }
}

#[cfg(test)]
#[cfg(unix)]
pub(super) mod tests {
    use super::fixture::{basis, facts, fake_bounds, fake_plan};
    use super::*;
    use crate::backend::staging::protocol::{StepEntry, StepState};
    use crate::setup::staging::record::OriginalFirmware;
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(in crate::setup) struct ScriptedHelper(pub VecDeque<Poll>);

    impl HelperRun for ScriptedHelper {
        fn poll(&mut self) -> Poll {
            if self.0.len() > 1 {
                self.0.pop_front().unwrap()
            } else {
                self.0.front().cloned().unwrap_or_default()
            }
        }
    }

    pub(in crate::setup) fn finished(ok: bool, code: Option<&str>) -> Poll {
        Poll {
            latest: None,
            outcome: Some(Outcome {
                ok,
                code: code.map(Into::into),
                message: Some(format!("helper said {}", code.unwrap_or("ok"))),
            }),
        }
    }

    pub(in crate::setup) fn progress(step: Step, done: u64, total: u64) -> Poll {
        Poll {
            latest: Some(Progress {
                step,
                done_bytes: done,
                total_bytes: total,
            }),
            outcome: None,
        }
    }

    pub(in crate::setup) type Launches = Arc<Mutex<Vec<Request>>>;

    pub(in crate::setup) struct Fakes {
        pub facts: HostFacts,
        pub records: Vec<Record>,
        pub script: Vec<Poll>,
        pub commands: Arc<Mutex<Vec<HostCommand>>>,
        pub launches: Launches,
        pub manifests: Arc<Mutex<Vec<Vec<u8>>>>,
        pub probes: Arc<AtomicUsize>,
    }

    impl Fakes {
        pub(in crate::setup) fn new(blockers: Vec<Blocker>) -> Self {
            Self {
                facts: facts(blockers),
                records: Vec::new(),
                script: vec![finished(true, None)],
                commands: Arc::default(),
                launches: Arc::default(),
                manifests: Arc::default(),
                probes: Arc::default(),
            }
        }

        pub(in crate::setup) fn runtime(&self) -> StagingRuntime {
            let facts = self.facts.clone();
            let records = self.records.clone();
            let script = self.script.clone();
            let commands = Arc::clone(&self.commands);
            let launches = Arc::clone(&self.launches);
            let manifests = Arc::clone(&self.manifests);
            let probes = Arc::clone(&self.probes);
            StagingRuntime {
                probe: Arc::new(move || {
                    probes.fetch_add(1, Ordering::SeqCst);
                    facts.clone()
                }),
                support_report: Arc::new(|| {
                    SupportReport::declared_model("Fixture", "Laptop", "Rev A").unwrap()
                }),
                compute: Arc::new(fake_plan),
                target_bounds: Arc::new(fake_bounds),
                launch: Arc::new(move |request| {
                    if let Ok(bytes) = std::fs::read(&request.manifest_path) {
                        manifests.lock().unwrap().push(bytes);
                    }
                    launches.lock().unwrap().push(request.clone());
                    Ok(Box::new(ScriptedHelper(script.clone().into())) as Box<dyn HelperRun>)
                }),
                pending_records: Arc::new(move || records.clone()),
                component_paths: Arc::new(|_| {
                    Ok(ComponentPaths {
                        staging_esp: "/verified/staging-esp.img".into(),
                        staging_root: "/verified/staging-root.img".into(),
                    })
                }),
                host_command: Arc::new(move |command| {
                    commands.lock().unwrap().push(command);
                    Ok(())
                }),
                poll_interval: Duration::from_millis(1),
            }
        }
    }

    pub(in crate::setup) fn record(operation: &str) -> Record {
        let plan = fake_plan(
            &basis(),
            Requirements {
                staging_esp_bytes: PROVISIONAL_STAGING_ESP_BYTES,
                staging_root_bytes: PROVISIONAL_STAGING_ROOT_BYTES,
                target_bytes: DEFAULT_TARGET_BYTES,
            },
        )
        .unwrap();
        Record {
            schema: 1,
            operation_id: operation.into(),
            plan_sha256: plan.digest().unwrap(),
            plan,
            release: ReleaseRef {
                release_id: "fixture-only".into(),
                manifest_sha256: "a".repeat(64),
                architecture: "x86_64".into(),
            },
            steps: vec![StepEntry {
                step: Step::WriteRoot,
                state: StepState::Intended,
                detail: serde_json::Map::new(),
                at: 0,
            }],
            original_firmware: OriginalFirmware {
                boot_order: vec!["0001".into()],
                boot_next: None,
                entries: std::collections::BTreeMap::default(),
            },
            owned_boot_entry: None,
            bundle: None,
            profile: serde_json::Map::new(),
        }
    }

    fn probed(fakes: &Fakes, has_release: bool) -> InternalInstall {
        let mut install = InternalInstall::new(fakes.runtime(), true, HostOs::Windows);
        let (facts, records) = install.probe_task().unwrap()();
        install.accept_probe(facts, records, has_release);
        install
    }

    fn wait_state(install: &mut InternalInstall, done: impl Fn(&RunState) -> bool) {
        let deadline = tilo_test_env::hang_deadline();
        while !done(install.run_state()) {
            install.poll();
            assert!(
                tilo_process_services::time::now() < deadline,
                "run did not finish"
            );
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    tilo_test_env::scenario! {
        fn the_internal_install_check_follows_blockers_and_replans_within_bounds;

        phase internal_install_check_readiness_and_remedies_follow_blockers;
        {
            {
                assert!(!install_allowed(None, None));
                assert!(!install_allowed(Some("0"), Some("true")));
                assert!(install_allowed(Some("1"), None));
                assert!(install_allowed(None, Some("1")));

                let fakes = Fakes::new(Vec::new());
                let mut guarded = InternalInstall::new(fakes.runtime(), false, HostOs::Windows);
                assert!(guarded.probe_task().is_none());
                assert_eq!(guarded.readiness(), &Readiness::NotEnabled);
                guarded.accept_probe(facts(Vec::new()), Vec::new(), true);
                assert!(!guarded.offers_full_os());
                assert_eq!(fakes.probes.load(Ordering::SeqCst), 0);
            }

            {
                let fakes = Fakes::new(Vec::new());
                let mut install = InternalInstall::new(fakes.runtime(), true, HostOs::Windows);
                assert_eq!(install.readiness(), &Readiness::Checking);
                assert!(!install.offers_full_os());

                assert_eq!(probed(&fakes, false).readiness(), &Readiness::NoRelease);
                let ready = probed(&fakes, true);
                assert!(ready.offers_full_os());
                assert!(ready.install_blocker(true).is_ok());
                assert!(ready.install_blocker(false).is_err());

                let remediable = probed(&Fakes::new(vec![Blocker::SecureBootOn]), true);
                assert!(remediable.offers_full_os());
                assert!(remediable.install_blocker(true).is_err());
                assert!(remediable.firmware_command().is_some());

                let unsupported = probed(&Fakes::new(vec![Blocker::NotGpt, Blocker::OnBattery]), true);
                assert_eq!(
                    unsupported.readiness(),
                    &Readiness::Unsupported(vec![Blocker::NotGpt])
                );
                assert!(!unsupported.offers_full_os());
                let blind = HostFacts {
                    basis: None,
                    bitlocker_protected: false,
                    blockers: Vec::new(),
                };
                install.accept_probe(blind, Vec::new(), true);
                assert!(!install.offers_full_os());
            }

            {
                let mut fakes = Fakes::new(vec![Blocker::SecureBootOn, Blocker::Hibernation]);
                fakes.facts.bitlocker_protected = true;
                let mut windows = probed(&fakes, true);
                assert_eq!(
                    windows.firmware_command(),
                    Some(HostCommand::FirmwareSettings {
                        suspend_bitlocker: true
                    })
                );
                assert!(windows.command_available(HostCommand::DisableFastStartup));
                assert!(!windows.command_available(HostCommand::Restart));
                let scan = windows.probe_task().unwrap();
                assert!(!windows.offers_full_os());
                assert!(windows.firmware_command().is_none());
                assert!(!windows.command_available(HostCommand::DisableFastStartup));
                let (facts, records) = scan();
                windows.accept_probe(facts, records, true);
                assert!(windows.firmware_command().is_some());

                let mut linux = InternalInstall::new(fakes.runtime(), true, HostOs::Linux);
                let (facts, records) = linux.probe_task().unwrap()();
                linux.accept_probe(facts, records, true);
                assert_eq!(
                    linux.firmware_command(),
                    Some(HostCommand::FirmwareSettings {
                        suspend_bitlocker: false
                    })
                );
                assert!(!linux.command_available(HostCommand::DisableFastStartup));
                assert!(
                    probed(&Fakes::new(Vec::new()), true)
                        .firmware_command()
                        .is_none()
                );
            }

            {
                for blocker in [
                    Blocker::NotUefi,
                    Blocker::SecureBootOn,
                    Blocker::BitlockerLocked,
                    Blocker::NotGpt,
                    Blocker::DiskUnsupported,
                    Blocker::Hibernation,
                    Blocker::InsufficientSpace,
                    Blocker::OnBattery,
                    Blocker::PendingOperation,
                    Blocker::ArchMismatch,
                ] {
                    assert_eq!(
                        serde_json::to_value(blocker).unwrap(),
                        serde_json::json!(blocker_key(blocker))
                    );
                    let text = blocker_text(blocker, HostOs::Windows);
                    assert!(!text.starts_with("imager-setup"), "{text}");
                }
                for step in [
                    Step::Shrink,
                    Step::CreateEsp,
                    Step::CreateRoot,
                    Step::WriteEsp,
                    Step::WriteRoot,
                    Step::Verify,
                    Step::Handoff,
                    Step::BootEntry,
                    Step::BootNext,
                    Step::RemoveBootNext,
                    Step::RemoveBootEntry,
                    Step::RemoveRoot,
                    Step::RemoveEsp,
                    Step::RestoreShrink,
                ] {
                    assert_eq!(
                        serde_json::to_value(step).unwrap(),
                        serde_json::json!(step_key(step))
                    );
                    let text = super::super::strings::t(&format!(
                        "imager-setup-internal-step-{}",
                        step_key(step)
                    ));
                    assert!(!text.starts_with("imager-setup"), "{text}");
                }
            }
        }

        phase internal_install_target_size_replans_within_bounds;
        {
            {
                let fakes = Fakes::new(Vec::new());
                let mut install = probed(&fakes, true);
                let (min, max) = install.bounds_gib().unwrap();
                assert_eq!(min, 35);
                assert_eq!(max, 400 - 120 - 42);
                let first = install.reviewed_digest().unwrap().unwrap();
                assert!(install.set_target_gib(min - 1).is_err());
                assert!(install.set_target_gib(max + 1).is_err());
                install.set_target_gib(100).unwrap();
                assert_eq!(install.target_bytes(), 100 * GIB);
                let Some(Ok(plan)) = install.plan() else {
                    panic!("plan")
                };
                assert_eq!(target_extent_bytes(plan), 100 * GIB);
                assert_ne!(install.reviewed_digest().unwrap().unwrap(), first);

                install.target_state().set(1000.0);
                assert!(install.poll());
                assert_eq!(install.target_bytes(), max * GIB);
            }

            {
                let fakes = Fakes::new(Vec::new());
                let mut install = probed(&fakes, true);
                let digest = install.reviewed_digest().unwrap().unwrap();
                install.begin_stage(&digest, true).unwrap();
                let intent = install.link.lock().intent.clone().unwrap();
                let reviewed = intent.plan.clone();
                let dir = tempfile::tempdir().unwrap();
                let manifest = selected_sizes(64 << 20, 40 * GIB);
                let request = stage_request(
                    &install.link,
                    &manifest,
                    intent,
                    dir.path(),
                )
                .unwrap();
                assert_ne!(request.plan_sha256, digest);
                assert_eq!(request.plan_sha256, request.plan.digest().unwrap());
                let s = request.plan.basis.disk.sector_bytes;
                assert_eq!(request.plan.staging_esp.extent().lbas() * s, 64 << 20);
                assert_eq!(
                    request.plan.target_extent.lbas(),
                    reviewed.target_extent.lbas()
                );
                let kept = |p: &Plan| p.shrink.as_ref().map_or(u64::MAX, |x| x.to_bytes);
                assert!(kept(&request.plan) >= kept(&reviewed));
            }

            {
                let fakes = Fakes::new(Vec::new());
                let mut install = probed(&fakes, true);
                let digest = install.reviewed_digest().unwrap().unwrap();
                install.begin_stage(&digest, true).unwrap();
                let intent = install.link.lock().intent.take().unwrap();
                let dir = tempfile::tempdir().unwrap();
                let outcome = stage_request(
                    &install.link,
                    &selected(48 * GIB),
                    intent,
                    dir.path(),
                )
                .unwrap_err();
                assert_eq!(outcome.code.as_deref(), Some("plan-stale"));
                install.link.finish(Action::Stage, &outcome);
                install.poll();
                assert!(install.take_reprobe());
                let (facts, records) = install.probe_task().unwrap()();
                install.accept_probe(facts, records, true);
                let Some(Ok(plan)) = install.plan() else {
                    panic!("replanned")
                };
                assert!(
                    partition_bytes(
                        plan,
                        plan.staging_root.first_lba,
                        plan.staging_root.last_lba
                    ) >= 48 * GIB
                );
                assert_ne!(install.reviewed_digest().unwrap().unwrap(), digest);
            }
        }
    }

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "one scenario test keeps each merged phase and its fresh fixture visible"
    )]
    fn internal_install_staging_binds_the_reviewed_request_and_reports_outcomes() {
        {
            let mut fakes = Fakes::new(vec![Blocker::PendingOperation]);
            assert!(probed(&fakes, true).helper_task(Action::Arm, "x").is_err());
            fakes.records = vec![record("op-1")];
            fakes.script = vec![progress(Step::BootNext, 0, 1), finished(true, None)];
            let mut install = probed(&fakes, true);
            assert!(install.helper_task(Action::Remove, "op-2").is_err());
            let task = install.helper_task(Action::Arm, "op-1").unwrap();
            assert!(install.is_running());
            assert!(install.helper_task(Action::Remove, "op-1").is_err());
            task();
            install.poll();
            assert_eq!(
                install.run_state(),
                &RunState::Succeeded {
                    action: Action::Arm
                }
            );
            assert!(install.can_restart());
            let launched = fakes.launches.lock().unwrap();
            assert_eq!(launched.len(), 1);
            assert_eq!(launched[0].action, Action::Arm);
            assert_eq!(launched[0].operation_id, "op-1");
            assert!(launched[0].manifest_path.is_empty());
        }

        {
            let mut fakes = Fakes::new(vec![Blocker::PendingOperation]);
            fakes.records = vec![record("op-1")];
            for code in ["plan-stale", "boot-next-busy", "digest-mismatch", "other"] {
                fakes.script = vec![finished(false, Some(code))];
                let mut install = probed(&fakes, true);
                install.helper_task(Action::Arm, "op-1").unwrap()();
                install.poll();
                let RunState::Failed { failure, .. } = install.run_state().clone() else {
                    panic!("{code} should fail");
                };
                assert_eq!(failure.code.as_deref(), Some(code));
                if code == "digest-mismatch" {
                    assert!(matches!(install.recovery(), Some((_, Recovery::Damaged))));
                    assert!(install.install_blocker(true).is_err());
                }
                assert!(install.take_reprobe());
                assert!(!install.take_reprobe());
                assert!(!install.can_restart());
                let text = failure_text(&failure, HostOs::Windows);
                assert!(!text.contains("imager-setup"), "{text}");
            }
        }

        {
            let fakes = Fakes::new(Vec::new());
            let mut install = probed(&fakes, true);
            assert!(install.begin_stage("stale", true).is_err());
            assert!(!install.is_running());
            let digest = install.reviewed_digest().unwrap().unwrap();
            assert!(install.begin_stage(&digest, false).is_err());
            install.begin_stage(&digest, true).unwrap();
            assert!(install.is_running());
            install.abort_stage("download", "worker refused".into());
            let RunState::Failed { failure, .. } = install.run_state() else {
                panic!("abort should fail");
            };
            assert_eq!(failure.code.as_deref(), Some("download"));
            assert!(install.link.lock().intent.is_none());
        }

        {
            let fakes = Fakes::new(Vec::new());
            let mut install = probed(&fakes, true);
            let digest = install.reviewed_digest().unwrap().unwrap();
            install.begin_stage(&digest, true).unwrap();
            let intent = install.link.lock().intent.clone().unwrap();
            let dir = tempfile::tempdir().unwrap();
            let manifest = selected(40 * GIB);
            let request = stage_request(&install.link, &manifest, intent, dir.path()).unwrap();
            assert_eq!(request.action, Action::Stage);
            assert_eq!(request.plan_sha256, digest);
            assert_eq!(request.plan.digest().unwrap(), digest);
            assert_eq!(request.release.release_id, "fixture-only");
            assert_eq!(request.release.architecture, "x86_64");
            assert_eq!(request.release.manifest_sha256, manifest.manifest_sha256());
            assert_eq!(
                request.component_paths.staging_esp,
                "/verified/staging-esp.img"
            );
            assert_eq!(
                std::fs::read(&request.manifest_path).unwrap(),
                manifest.bytes()
            );
            assert_eq!(
                install.link.lock().requirements,
                Some((PROVISIONAL_STAGING_ESP_BYTES, 40 * GIB))
            );
        }

        {
            let a = new_operation_id();
            let b = new_operation_id();
            assert_ne!(a, b);
            assert_eq!(a.len(), 36);
            assert_eq!(&a[14..15], "4");
            assert!(matches!(&a[19..20], "8" | "9" | "a" | "b"));
        }

        {
            let mut fakes = Fakes::new(vec![Blocker::PendingOperation]);
            fakes.records = vec![record("op-1")];
            fakes.script = vec![
                progress(Step::Verify, 5, 10),
                Poll::default(),
                finished(true, None),
            ];
            let mut install = probed(&fakes, true);
            let task = install.helper_task(Action::Remove, "op-1").unwrap();
            let thread = std::thread::spawn(task);
            wait_state(&mut install, |state| {
                !matches!(state, RunState::Running { .. })
            });
            thread.join().unwrap();
            assert_eq!(
                install.run_state(),
                &RunState::Succeeded {
                    action: Action::Remove
                }
            );
            assert!(install.take_reprobe());
        }
    }

    fn selected(root_minimum: u64) -> SelectedManifest {
        selected_sizes(PROVISIONAL_STAGING_ESP_BYTES, root_minimum)
    }

    fn selected_sizes(esp_minimum: u64, root_minimum: u64) -> SelectedManifest {
        let mut manifest = crate::setup::internal_bundle::tests::fixture();
        manifest["components"][0]["minimum_partition_bytes"] = serde_json::json!(esp_minimum);
        manifest["components"][1]["minimum_partition_bytes"] = serde_json::json!(root_minimum);
        let bytes = crate::setup::internal_bundle::tests::bytes(&manifest);
        let release = crate::release::InternalRelease::transport_fixture(
            &bytes,
            "https://code.tilo.so/releases/manifest.json",
        );
        SelectedManifest::from_bytes(&release, bytes).unwrap()
    }
}
