//! This device's timing diagnostics, as the daemon publishes them and applies them
//! (`device:diagnostics`): which of its apps are measured, with which flags, and the
//! launches it made as the history lists them.
//!
//! The setting is the device's, like its server settings ([`super::server_settings`]):
//! the daemon reads it from its own store and passes the flags a launch is measured with
//! in that launch's environment, so one path reaches every launcher. Settings shows the
//! reading and changes it by its actions.
//!
//! Only the daemon has the implementation ([`Published`]): an app attached to the daemon
//! reads and changes the resource there, and an app a desktop session runs reaches the
//! same one through the session, which reads and invokes it on the shell link as that app.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use serde_json::{Map, Value};
use tilo_lock::MutexRecover as _;
use tilo_resource::{decode, offer};

use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_app_host::services::{Caller, PublishedResources, Reading, ResourceWatch};
use tokio::sync::{mpsc, oneshot};

/// The resource this device's timing diagnostics are published under.
pub const RESOURCE: &str = "device:diagnostics";

/// The application whose window shows and changes this device's diagnostics: the only
/// caller the setting is read and changed for.
const SETTINGS_APP: &str = tilo_app_id::apps::SETTINGS;

/// The file the setting is kept in, under the device's own store.
const FILE: &str = "diagnostics.timing.json";

/// The environment a measured launch is told its GPU stage timing by.
pub const GPU_STAGES_ENV: &str = "TILO_PROFILE_GPU_STAGES";
/// The environment a measured launch is told its presentation timing by.
pub const PRESENTATION_ENV: &str = "TILO_PROFILE_PRESENTATION";
/// The name this launch is measured by, which its first frame is reported with.
pub const LAUNCH_ID_ENV: &str = "TILO_LAUNCH_ID";

/// The timing a launch is measured with.
#[derive(
    Clone,
    Copy,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct Flags {
    /// Record the timing of each GPU stage.
    pub gpu_stages: bool,
    /// Record what input and presentation cost.
    pub presentation: bool,
}

impl Flags {
    /// Whether any flag is set.
    #[must_use]
    pub const fn any(self) -> bool {
        self.gpu_stages || self.presentation
    }
}

/// One app this device measures, with the flags it is measured with.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct TimingApp {
    /// The app, by its id.
    pub app: String,
    /// The flags its launches are measured with.
    pub flags: Flags,
}

/// Which apps this device measures, with which flags.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct Timing {
    /// The flags every app is measured with.
    pub all: Flags,
    /// The apps measured with flags of their own, which stand for them in place of
    /// [`Self::all`].
    pub apps: Vec<TimingApp>,
}

impl Timing {
    /// The flags `app`'s launches are measured with.
    #[must_use]
    pub fn flags_for(&self, app: &str) -> Flags {
        self.apps
            .iter()
            .find(|timed| timed.app == app)
            .map_or(self.all, |timed| timed.flags)
    }

    /// Measure `app` (or every app, when it names none) with `flags`.
    pub fn set(&mut self, app: Option<&str>, flags: Flags) {
        let Some(app) = app.map(str::trim).filter(|app| !app.is_empty()) else {
            self.all = flags;
            return;
        };
        match self.apps.iter_mut().find(|timed| timed.app == app) {
            Some(timed) => timed.flags = flags,
            None => self.apps.push(TimingApp {
                app: app.to_owned(),
                flags,
            }),
        }
    }
}

/// The launches the history lists: at most [`HISTORY`] of the most recent.
pub const HISTORY: usize = 50;

/// One launch this device made, as the history lists it.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct Launch {
    /// The app that was started.
    pub app: String,
    /// The workspace it opened in.
    pub workspace: String,
    /// When its process started, in milliseconds since the Unix epoch.
    pub started_ms: u64,
    /// The flags it was measured with.
    pub flags: Flags,
    /// The name its first frame is reported by, when nothing was measured.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub launch_id: Option<String>,
    /// From its process starting to its first presented frame.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub first_frame_ms: Option<u64>,
}

/// The `device:diagnostics` reading: which apps are measured, and the launches made.
#[derive(
    Clone,
    Debug,
    Default,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    tilo_resource::JsonSchema,
)]
#[serde(default, rename_all = "kebab-case")]
pub struct Diagnostics {
    /// Whether this device has a timing setting, written when its person first changes one.
    pub configured: bool,
    /// Why the setting could not be read or saved, when it could not.
    pub problem: Option<String>,
    /// Which apps are measured, with which flags.
    pub timing: Timing,
    /// The launches this device made lately, newest first.
    pub launches: Vec<Launch>,
    /// The device's clock as the reading was made, in milliseconds since the Unix epoch:
    /// what a view says the launches' ages by.
    pub now_ms: u64,
}

/// The `device:diagnostics` resource, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.device.diagnostics", label = "Timing diagnostics")]
pub struct DiagnosticsReading;

/// The `device:diagnostics` resource's actions.
#[derive(Clone, Debug, PartialEq, tilo_resource::Effect)]
#[effect(operation = "so.tilo.device.diagnostics")]
pub enum DiagnosticsAction {
    /// Measure every app, or one app, with these flags, or stop measuring it.
    #[effect(kind = "outside")]
    #[effect(
        own_device,
        idempotent,
        icon = "activity",
        keywords = "timing, profile, gpu stages, presentation, diagnostics"
    )]
    SetTiming {
        /// The app measured; empty measures every app.
        #[param("The app measured, or empty for every app")]
        app: Option<String>,
        /// Record the timing of each GPU stage.
        #[param("Whether to record GPU stage timing")]
        gpu_stages: bool,
        /// Record what input and presentation cost.
        #[param("Whether to record presentation timing")]
        presentation: bool,
    },
}

/// The `device:diagnostics` resource as a view of another language reads and changes it:
/// its reading ([`Diagnostics`]) as its fields and its actions ([`DiagnosticsAction`]) as
/// its verbs, under the short kind the device's surface names (`diagnostics`).
#[must_use]
pub fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<Diagnostics, DiagnosticsAction>(
        "diagnostics",
        "Timing diagnostics",
    )
}

/// The `device:diagnostics` resource as this daemon publishes it, for the action decoder.
fn resource() -> ResourceSpec {
    offer::<DiagnosticsAction>(tilo_resource::typed_resource::<DiagnosticsReading>(
        RESOURCE,
        "Timing diagnostics",
    ))
}

/// The setting kept where this device keeps it: read from its own store, and written
/// there as its person changes it.
pub struct Served {
    path: Option<PathBuf>,
    timing: Timing,
    problem: Option<String>,
    configured: bool,
    /// The launches this device made lately, newest first.
    launches: Vec<Launch>,
    revision: u64,
}

impl Served {
    /// The timing set at the device's own store.
    #[must_use]
    pub fn this_device() -> Self {
        Self::at(tilo_paths::device_data_dir().map(|dir| dir.join(FILE)))
    }

    /// The timing kept at `path` (`None` keeps it for this session only).
    #[must_use]
    pub fn at(path: Option<PathBuf>) -> Self {
        let (timing, problem, configured) = match path.as_deref().map(std::fs::read) {
            None => (Timing::default(), None, false),
            Some(Err(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                (Timing::default(), None, false)
            }
            Some(Err(error)) => (
                Timing::default(),
                Some(format!(
                    "This device's timing setting could not be read: {error}"
                )),
                false,
            ),
            Some(Ok(bytes)) => match serde_json::from_slice::<Timing>(&bytes) {
                Ok(timing) => (timing, None, true),
                Err(error) => (
                    Timing::default(),
                    Some(format!(
                        "This device's timing setting could not be read: {error}"
                    )),
                    false,
                ),
            },
        };
        Self {
            path,
            timing,
            problem,
            configured,
            launches: Vec::new(),
            revision: 1,
        }
    }

    /// The reading as it stands.
    #[must_use]
    pub fn reading(&self) -> Diagnostics {
        Diagnostics {
            configured: self.configured,
            problem: self.problem.clone(),
            timing: self.timing.clone(),
            launches: self.launches.clone(),
            now_ms: tilo_clock::unix_now_ms(),
        }
    }

    /// The revision the reading stands at.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The flags a launch of `app` is measured with.
    #[must_use]
    pub fn flags_for(&self, app: &str) -> Flags {
        self.timing.flags_for(app)
    }

    /// Note a launch of `app` in `workspace` that started at `started_ms`, measured with
    /// `flags`: the history keeps the [`HISTORY`] most recent, and answers the name its
    /// first frame is reported by. `None` for a launch nothing measures.
    pub fn begun(
        &mut self,
        app: &str,
        workspace: &str,
        started_ms: u64,
        flags: Flags,
    ) -> Option<String> {
        let launch_id = flags
            .any()
            .then(|| format!("{app}@{started_ms}#{}", self.revision));
        self.launch(Launch {
            app: app.to_owned(),
            workspace: workspace.to_owned(),
            started_ms,
            flags,
            launch_id: launch_id.clone(),
            first_frame_ms: None,
        });
        launch_id
    }

    /// Note a launch of `app` as the history lists it, keeping the newest [`HISTORY`].
    pub fn launch(&mut self, launch: Launch) {
        self.launches.insert(0, launch);
        self.launches.truncate(HISTORY);
        self.revision = self.revision.wrapping_add(1).max(1);
    }

    /// The first frame of the launch named `launch_id` was presented at `presented_ms`: the
    /// history says how long after its process started. Whether it named one this device
    /// made.
    pub fn first_frame_at(&mut self, launch_id: &str, presented_ms: u64) -> bool {
        let Some(launch) = self
            .launches
            .iter_mut()
            .find(|launch| launch.launch_id.as_deref() == Some(launch_id))
        else {
            return false;
        };
        launch.first_frame_ms = Some(presented_ms.saturating_sub(launch.started_ms));
        self.revision = self.revision.wrapping_add(1).max(1);
        true
    }

    /// Apply `action` of the resource with `arguments` to this device's timing, and save it
    /// where it lives.
    ///
    /// # Errors
    /// The action is unknown, its arguments do not name a setting, or the setting could not
    /// be saved: it stays as it was.
    pub fn apply(&mut self, action: &str, arguments: &Map<String, Value>) -> Result<(), ApiError> {
        let published = [resource()];
        let effect = decode::<DiagnosticsAction>(&published, RESOURCE, action, arguments)?;
        let DiagnosticsAction::SetTiming {
            app,
            gpu_stages,
            presentation,
        } = effect;
        let flags = Flags {
            gpu_stages,
            presentation,
        };
        let mut timing = self.timing.clone();
        timing.set(app.as_deref(), flags);
        if let Some(path) = &self.path {
            let bytes = serde_json::to_vec_pretty(&timing).map_err(|error| {
                ApiError::Failed(format!("The setting could not be written: {error}"))
            })?;
            if let Err(error) = save(path, &bytes) {
                tracing::warn!(
                    target: "tilo::device",
                    %error,
                    path = %path.display(),
                    "this device's timing setting could not be saved"
                );
                return Err(ApiError::Failed(format!(
                    "This device's timing setting could not be saved: {error}"
                )));
            }
        }
        self.timing = timing;
        self.configured = true;
        self.problem = None;
        self.revision = self.revision.wrapping_add(1).max(1);
        Ok(())
    }
}

/// Write `bytes` at `path` as the device's own file, staging it into place.
fn save(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    tilo_files::native::atomic::write_private(path, bytes)
}

/// The one copy of this device's diagnostics: what its launches read their flags from, and
/// what the service publishes.
static KEPT: OnceLock<Arc<std::sync::Mutex<Served>>> = OnceLock::new();

/// The one copy of this device's diagnostics.
#[must_use]
pub fn kept() -> &'static Arc<std::sync::Mutex<Served>> {
    KEPT.get_or_init(|| Arc::new(std::sync::Mutex::new(Served::this_device())))
}

/// Keep `served` as this device's diagnostics from now on: what a test's device does, once.
pub fn keep(served: Served) {
    let _ = KEPT.set(Arc::new(std::sync::Mutex::new(served)));
}

/// The reading as this device has it now.
#[must_use]
pub fn reading() -> Diagnostics {
    kept().lock_recover().reading()
}

/// The flags this device measures a launch of `app` with.
#[must_use]
pub fn flags_for(app: &str) -> Flags {
    kept().lock_recover().flags_for(app)
}

/// Note the launch of `app` in `workspace` this device is starting, and answer the
/// environment that measures it: each flag set, or removed so the daemon's own environment
/// never reaches it, and the name its first frame is reported by when it is measured.
#[must_use]
pub fn begun(app: &str, workspace: &str) -> Vec<(&'static str, Option<String>)> {
    let started_ms = tilo_clock::unix_now_ms();
    let (flags, launch_id) = {
        let mut kept = kept().lock_recover();
        let flags = kept.flags_for(app);
        let launch_id = kept.begun(app, workspace, started_ms, flags);
        drop(kept);
        (flags, launch_id)
    };
    tell();
    vec![
        (GPU_STAGES_ENV, flags.gpu_stages.then(|| "1".to_owned())),
        (PRESENTATION_ENV, flags.presentation.then(|| "1".to_owned())),
        (LAUNCH_ID_ENV, launch_id),
    ]
}

/// The service the daemon publishes the resource through, once it built one: what the
/// history's first frames are followed by, though they land off any call.
fn published_service() -> &'static std::sync::Mutex<Option<Arc<Published>>> {
    static PUBLISHED: std::sync::Mutex<Option<Arc<Published>>> = std::sync::Mutex::new(None);
    &PUBLISHED
}

/// Publish the resource through `published` from now on: the reading a view follows moves
/// with each first frame the history takes.
pub fn publish_through(published: &Arc<Published>) {
    *published_service().lock_recover() = Some(Arc::clone(published));
}

/// Send every watcher the reading as it stands, after something moved off a call.
fn tell() {
    let published = published_service().lock_recover().clone();
    if let Some(published) = published {
        published.publish();
    }
}

/// `line`, as a measured launch said it on the error output this device reads: the first
/// frame it presented, which the history notes against the launch it names. Whether the
/// line was one.
pub fn heard(line: &str) -> bool {
    if !line.contains("application first frame presented") {
        return false;
    }
    let Some(launch) = field(line, "launch_id") else {
        return false;
    };
    let heard = kept()
        .lock_recover()
        .first_frame_at(&launch, tilo_clock::unix_now_ms());
    if heard {
        tell();
    }
    heard
}

/// The value of `field` in `line`, as the launch latency's lines carry them
/// (`launch_id=so.tilo.notes@…`, `launch_id="so.tilo.notes@…"`).
fn field(line: &str, field: &str) -> Option<String> {
    let rest = line.split_once(&format!("{field}="))?.1;
    let rest = rest.trim_start();
    let value = match rest.strip_prefix('"') {
        Some(quoted) => quoted.split_once('"')?.0,
        None => rest.split_whitespace().next()?,
    };
    (!value.is_empty()).then(|| value.to_owned())
}

/// This device's timing diagnostics as the daemon's broker publishes them to the apps
/// attached to it, and to the person's shell: the reading every view follows, and the
/// action that changes it, applied to the timing this device keeps.
pub struct Published {
    served: Arc<std::sync::Mutex<Served>>,
    watches: std::sync::Mutex<Vec<Watch>>,
    next_watch: AtomicU64,
}

/// One app's watch of the resource: where its readings go, and the revision it was last
/// sent.
struct Watch {
    id: ResourceWatch,
    sink: mpsc::UnboundedSender<runtime_collab::wire::Event>,
    revision: u64,
}

/// Why a caller may not read or change this device's timing diagnostics.
fn refused() -> String {
    "this device's timing diagnostics are Settings' to show".to_owned()
}

/// Whether `caller` may read and change this device's timing diagnostics. Settings' window
/// is the caller: the setting is this device's, not any app's.
fn granted(caller: &Caller) -> bool {
    caller.app_id == SETTINGS_APP
}

impl Published {
    /// The daemon's view of `served`.
    #[must_use]
    pub fn new(served: Served) -> Self {
        Self {
            served: Arc::new(std::sync::Mutex::new(served)),
            watches: std::sync::Mutex::default(),
            next_watch: AtomicU64::new(1),
        }
    }

    /// The daemon's view of the one copy this device keeps ([`kept`]).
    #[must_use]
    pub fn this_device() -> Self {
        Self {
            served: Arc::clone(kept()),
            watches: std::sync::Mutex::default(),
            next_watch: AtomicU64::new(1),
        }
    }

    /// The reading as it stands, encoded for the wire.
    fn encoded(&self) -> (u64, Option<Vec<u8>>) {
        let served = self.served.lock_recover();
        let reading = serde_json::to_vec(&served.reading()).ok();
        (served.revision(), reading)
    }

    /// Send every watcher of the resource the reading as it stands now.
    fn publish(&self) {
        let (revision, reading) = self.encoded();
        let mut watches = self.watches.lock_recover();
        watches.retain_mut(|watch| {
            if watch.revision == revision {
                return true;
            }
            watch.revision = revision;
            watch
                .sink
                .send(runtime_collab::wire::Event::Reading {
                    resource: RESOURCE.to_owned(),
                    revision,
                    reading: reading.clone(),
                })
                .is_ok()
        });
    }
}

impl PublishedResources for Published {
    fn snapshot(
        &self,
        caller: &Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = oneshot::channel();
        let answer = if resource != RESOURCE {
            Ok((0, None))
        } else if granted(caller) {
            Ok(self.encoded())
        } else {
            Err(refused())
        };
        let _ = reply.send(answer);
        answered
    }

    fn watch(
        &self,
        caller: &Caller,
        resource: &str,
        sink: mpsc::UnboundedSender<runtime_collab::wire::Event>,
    ) -> Result<ResourceWatch, String> {
        if resource != RESOURCE {
            return Err(format!("this device publishes no `{resource}` resource"));
        }
        if !granted(caller) {
            return Err(refused());
        }
        let (revision, reading) = self.encoded();
        let _ = sink.send(runtime_collab::wire::Event::Reading {
            resource: RESOURCE.to_owned(),
            revision,
            reading,
        });
        let id = ResourceWatch::new(self.next_watch.fetch_add(1, Ordering::Relaxed));
        self.watches
            .lock_recover()
            .push(Watch { id, sink, revision });
        Ok(id)
    }

    fn unwatch(&self, watch: ResourceWatch) {
        self.watches.lock_recover().retain(|held| held.id != watch);
    }

    fn invoke(
        &self,
        caller: &Caller,
        resource: &str,
        action: &str,
        arguments: Vec<u8>,
    ) -> oneshot::Receiver<runtime_collab::wire::Receipt> {
        let (reply, answered) = oneshot::channel();
        if resource != RESOURCE {
            let _ = reply.send(runtime_collab::wire::Receipt::Refused {
                code: "unknown_action".into(),
                message: format!("this device publishes no `{resource}` resource"),
            });
            return answered;
        }
        if !granted(caller) {
            let _ = reply.send(runtime_collab::wire::Receipt::Refused {
                code: "not_granted".into(),
                message: refused(),
            });
            return answered;
        }
        let arguments = match serde_json::from_slice::<Map<String, Value>>(&arguments) {
            Ok(arguments) => arguments,
            Err(error) => {
                let _ = reply.send(runtime_collab::wire::Receipt::Refused {
                    code: "invalid_arguments".into(),
                    message: format!("the arguments are not a JSON object: {error}"),
                });
                return answered;
            }
        };
        let answer = self.served.lock_recover().apply(action, &arguments);
        let receipt = match answer {
            Ok(()) => runtime_collab::wire::Receipt::Done(
                serde_json::to_vec(&ActionOutput::default()).unwrap_or_default(),
            ),
            Err(error) => runtime_collab::wire::Receipt::Refused {
                code: error.code().to_owned(),
                message: error.to_string(),
            },
        };
        self.publish();
        let _ = reply.send(receipt);
        answered
    }
}

#[cfg(test)]
mod tests;
