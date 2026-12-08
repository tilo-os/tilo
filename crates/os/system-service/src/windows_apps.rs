//! The `windows-apps` resource: this computer's Windows programs and appliance, beside the
//! compatibility layer's own `windows-compat` reading.
//!
//! What reads them is the session's compatibility service, which the session hands over as a
//! [`WindowsManager`]; the resource's reading is one projection of it for the app and workspace
//! reading, and its actions run through the same service the Windows Apps manager used to reach
//! over its own connection.
//!
//! The resource is served by a service of its own ([`WindowsAppsService`]), apart from the
//! machine's readings: the compatibility service is the session's wherever it starts apps, a
//! session in another desktop's window included, while the machine's readings are served only by
//! the session that owns the machine.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use tilo_actions::{ApiError, ResourceSpec};
use tilo_resource::Effect as _;
use tilo_service::{Service, Started, Wake, Worker, decode, offer, reading};
use tilo_system_resources::windows_apps::{
    AppStatus, WINDOWS_APPS, WINDOWS_PROGRAM, WindowsApps, WindowsAppsAction, WindowsProblem,
    WindowsProgram, WindowsProgramAction, program_id,
};

use crate::i18n::name;

/// The `windows-apps` resource, as a declared type.
#[derive(tilo_resource::Row)]
#[row(kind = "so.tilo.system.windows-apps", label = "Windows Apps")]
pub struct WindowsAppsReading;

/// The `windows-apps` resource reading `windows`, with every program it lists a row of its own:
/// search finds a program by its name, and a caller opens or stops a running one on the address
/// its row carries.
#[must_use]
pub fn resource(windows: &WindowsApps) -> ResourceSpec {
    let programs = windows.apps.iter().filter_map(|app| {
        let id = program_id(&app.id)?;
        let mut bindings = tilo_resource::RowBindings::new();
        if app.launch_available.yes() {
            bindings = bindings.bind(WindowsProgramAction::LAUNCH, NO_ARGUMENTS);
        }
        if app.status == AppStatus::Running {
            bindings = bindings.bind(WindowsProgramAction::STOP, NO_ARGUMENTS);
        }
        let row =
            tilo_resource::LiveRow::typed_with::<WindowsProgram>(id, app.name.clone(), &bindings);
        // The row opens *this* program: search lists it by the program's own name, and a
        // person or an agent chooses "Photoshop" rather than a second, anonymous "Open".
        let row = if app.launch_available.yes() {
            row.labelled(WindowsProgramAction::LAUNCH, app.name.clone())
        } else {
            row
        };
        Some(row.into_resource())
    });
    offer::<WindowsAppsAction>(tilo_resource::typed_resource::<WindowsAppsReading>(
        WINDOWS_APPS,
        name("so.tilo.system.windows-apps", "Windows Apps"),
    ))
    .with_children(programs)
}

/// No argument bound: a program's own action knows the program by the address it is called on.
const NO_ARGUMENTS: [(&str, serde_json::Value); 0] = [];

/// The `windows-apps` resource's surface, as a shell reads it over `so.tilo.device`.
#[must_use]
pub fn surface() -> tilo_resource::surface::Surface {
    tilo_resource::surface::reading_surface::<WindowsApps, WindowsAppsAction>(
        WINDOWS_APPS,
        "Windows Apps",
    )
}

/// What reads and changes this computer's Windows programs, as the session's compatibility
/// service answers it.
pub trait WindowsManager: Send + Sync {
    /// What the programs, the appliance and the layer read as now, for an app in `workspace`. It
    /// may wait on the compatibility service and on the session, so the service reads it on its
    /// worker, never on the session's loop.
    fn reading(&self, workspace: &str) -> WindowsApps;

    /// Whether the compatibility service runs now: a cheap look, taken on the session's loop.
    fn serving(&self) -> bool;

    /// Carry out `action` for an app in `workspace`.
    ///
    /// # Errors
    /// Why it did not happen, as the device names it.
    fn change(&self, workspace: &str, action: &WindowsAppsAction) -> Result<(), WindowsProblem>;
}

/// How long a workspace's reading is served before the manager is asked again.
const FRESH: Duration = Duration::from_secs(2);

/// What landed on the worker: an action and what it came to, or a workspace's reading.
enum Landed {
    Action {
        action: String,
        result: Result<(), WindowsProblem>,
    },
    Reading {
        workspace: String,
        reading: Box<WindowsApps>,
    },
}

/// The programs as the service last read them, by the workspace the reader is in, with when they
/// were read (none once something moved them), the workspaces whose reading is on its way, and
/// the actions taken and not landed yet.
#[derive(Default)]
struct Cache {
    by_workspace: std::collections::HashMap<String, (Option<Instant>, WindowsApps)>,
    reading: std::collections::HashSet<String>,
    pending: Vec<String>,
    problem: Option<WindowsProblem>,
}

impl Cache {
    /// Every reading held is read again the next time it is asked for.
    fn moved(&mut self) {
        for (at, _) in self.by_workspace.values_mut() {
            *at = None;
        }
    }
}

/// The `windows-apps` resource as a service of the session: this computer's Windows programs
/// and appliance, read through the compatibility service's [`WindowsManager`]. Its readings and
/// actions run on a worker of their own: a read answers what was last read, and the published
/// reading moves when a fresh one lands.
pub struct WindowsAppsService {
    worker: Worker<dyn WindowsManager, Landed>,
    manager: Arc<dyn WindowsManager>,
    cache: Mutex<Cache>,
    /// Whether a published reading said the compatibility service runs: until one does, each
    /// pass reads again, so the reading moves the moment the service starts.
    serving: bool,
}

impl WindowsAppsService {
    /// The service over `manager`, waking `wake` when a reading or an action landed. It starts
    /// reading the programs at once.
    ///
    /// # Errors
    /// The worker's thread did not start.
    pub fn new(manager: Arc<dyn WindowsManager>, wake: Option<Wake>) -> std::io::Result<Self> {
        let service = Self {
            worker: Worker::spawn("tilo-windows-apps", Arc::clone(&manager), wake)?,
            manager,
            cache: Mutex::default(),
            serving: false,
        };
        service.reading("");
        Ok(service)
    }

    /// The programs as an app in `workspace` reads them, as last read: for a workspace not read
    /// yet, as read for the device. A reading older than [`FRESH`], or one something moved since,
    /// is read again on the worker.
    fn reading(&self, workspace: &str) -> WindowsApps {
        let mut cache = self.held();
        let held = cache.by_workspace.get(workspace).cloned();
        let fresh = held
            .as_ref()
            .and_then(|(at, _)| *at)
            .is_some_and(|at| at.elapsed() < FRESH);
        if !fresh && cache.reading.insert(workspace.to_owned()) {
            let workspace = workspace.to_owned();
            self.worker.run(move |manager| Landed::Reading {
                reading: Box::new(manager.reading(&workspace)),
                workspace,
            });
        }
        let mut reading = held
            .or_else(|| cache.by_workspace.get("").cloned())
            .map(|(_, reading)| reading)
            .unwrap_or_default();
        reading.pending.clone_from(&cache.pending);
        reading.problem.clone_from(&cache.problem);
        drop(cache);
        reading
    }

    /// Carry out `action` for an app in `workspace`, landing what it came to.
    fn start(&self, workspace: &str, action: WindowsAppsAction) -> Started {
        let id = action.id().to_owned();
        {
            let mut cache = self.held();
            cache.pending.push(id.clone());
            cache.problem = None;
            cache.moved();
        }
        let workspace = workspace.to_owned();
        self.worker.run(move |manager| Landed::Action {
            action: id,
            result: manager.change(&workspace, &action),
        });
        Started::Accepted
    }

    /// An action on the resource, or on one program of it (`windows-program:<id>`, the address
    /// its row carries), for an app in `workspace`.
    fn act(
        &self,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        let published = self.resources();
        if resource == WINDOWS_APPS {
            let action = decode::<WindowsAppsAction>(&published, resource, action, arguments)?;
            return Ok(self.start(workspace, action));
        }
        let Some(program) = resource
            .split_once(':')
            .filter(|(kind, _)| *kind == WINDOWS_PROGRAM)
            .map(|(_, program)| program.to_owned())
        else {
            return Err(ApiError::Unknown(tilo_actions::ActionAddress::new(
                resource, action,
            )));
        };
        let action = match decode::<WindowsProgramAction>(&published, resource, action, arguments)?
        {
            WindowsProgramAction::Launch => WindowsAppsAction::Launch { program },
            WindowsProgramAction::Stop => WindowsAppsAction::Stop { program },
        };
        Ok(self.start(workspace, action))
    }

    /// The cache, whatever a panicking reader left behind.
    fn held(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.cache
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Take in what landed: whether the published reading moved.
    fn land(&self, landed: Vec<Landed>) -> bool {
        let mut cache = self.held();
        let mut moved = false;
        for landed in landed {
            match landed {
                Landed::Action { action, result } => {
                    cache.pending.retain(|id| *id != action);
                    cache.problem = result.err();
                    cache.moved();
                    moved = true;
                }
                Landed::Reading { workspace, reading } => {
                    cache.reading.remove(&workspace);
                    // A workspace read for the first time was answered the device's reading.
                    let answered = cache
                        .by_workspace
                        .get(&workspace)
                        .or_else(|| cache.by_workspace.get(""))
                        .map(|(_, held)| held);
                    moved |= answered != Some(&*reading);
                    cache
                        .by_workspace
                        .insert(workspace, (Some(Instant::now()), *reading));
                }
            }
        }
        moved
    }
}

impl Service for WindowsAppsService {
    fn resources(&self) -> Vec<ResourceSpec> {
        vec![resource(&self.reading(""))]
    }

    fn read(&self, resource: &str) -> Option<Value> {
        (resource == WINDOWS_APPS).then(|| reading(&self.reading("")))
    }

    /// Every program this computer can open, a row of search that opens the Windows Apps window
    /// at its page.
    fn search_rows(&self) -> Vec<(String, tilo_actions::ReadingRow)> {
        crate::rows::windows_rows(&self.reading(""))
    }

    /// The programs answered for the workspace reading them: a program opens under that
    /// workspace's sandbox, and its running state is read there.
    fn read_for(&self, _app: &str, workspace: &str, resource: &str) -> Option<Value> {
        (resource == WINDOWS_APPS).then(|| reading(&self.reading(workspace)))
    }

    fn invoke(
        &mut self,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.act("", resource, action, arguments)
    }

    fn invoke_for(
        &mut self,
        _invoker: &tilo_actions::ActionInvoker,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.act(workspace, resource, action, arguments)
    }

    fn poll(&mut self) -> bool {
        // The compatibility service starts on a thread of its own, after the session published
        // its first reading: the pass it wakes reads again, and the reading moves as that lands.
        if !self.serving && self.manager.serving() {
            self.serving = true;
            self.held().moved();
            self.reading("");
        }
        self.land(self.worker.landed())
    }

    fn settle(&mut self) {
        self.land(self.worker.settle());
    }
}
