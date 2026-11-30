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
    /// What the programs, the appliance and the layer read as now, for an app in `workspace`.
    fn reading(&self, workspace: &str) -> WindowsApps;

    /// Carry out `action` for an app in `workspace`.
    ///
    /// # Errors
    /// Why it did not happen, as the device names it.
    fn change(&self, workspace: &str, action: &WindowsAppsAction) -> Result<(), WindowsProblem>;
}

/// How long a workspace's reading is served before the manager is asked again.
const FRESH: Duration = Duration::from_secs(2);

/// An action on the Windows programs that landed: what it came to.
struct Landed {
    action: String,
    result: Result<(), WindowsProblem>,
}

/// The programs as the service last read them, by the workspace the reader is in, and the actions
/// taken and not landed yet.
#[derive(Default)]
struct Cache {
    by_workspace: std::collections::HashMap<String, (Instant, WindowsApps)>,
    pending: Vec<String>,
    problem: Option<WindowsProblem>,
}

/// The `windows-apps` resource as a service of the session: this computer's Windows programs
/// and appliance, read through the compatibility service's [`WindowsManager`], and its actions
/// carried out on a worker of their own.
pub struct WindowsAppsService {
    worker: Worker<dyn WindowsManager, Landed>,
    manager: Arc<dyn WindowsManager>,
    cache: Mutex<Cache>,
    /// Whether a published reading said the compatibility service runs: until one does, each
    /// pass reads again, so the reading moves the moment the service starts.
    serving: bool,
}

impl WindowsAppsService {
    /// The service over `manager`, waking `wake` when an action landed.
    ///
    /// # Errors
    /// The worker's thread did not start.
    pub fn new(manager: Arc<dyn WindowsManager>, wake: Option<Wake>) -> std::io::Result<Self> {
        Ok(Self {
            worker: Worker::spawn("tilo-windows-apps", Arc::clone(&manager), wake)?,
            manager,
            cache: Mutex::default(),
            serving: false,
        })
    }

    /// The programs as an app in `workspace` reads them now, with the actions still running and
    /// why the last one did not.
    fn reading(&self, workspace: &str) -> WindowsApps {
        let fresh = self
            .held()
            .by_workspace
            .get(workspace)
            .filter(|(at, _)| at.elapsed() < FRESH)
            .map(|(_, reading)| reading.clone());
        let mut reading = fresh.unwrap_or_else(|| {
            let reading = self.manager.reading(workspace);
            self.held()
                .by_workspace
                .insert(workspace.to_owned(), (Instant::now(), reading.clone()));
            reading
        });
        let cache = self.held();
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
            cache.by_workspace.clear();
        }
        let workspace = workspace.to_owned();
        self.worker.run(move |manager| Landed {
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

    fn land(&self, landed: Vec<Landed>) -> bool {
        if landed.is_empty() {
            return false;
        }
        let mut cache = self.held();
        for Landed { action, result } in landed {
            cache.pending.retain(|id| *id != action);
            cache.problem = result.err();
        }
        cache.by_workspace.clear();
        true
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
        _app: &str,
        workspace: &str,
        resource: &str,
        action: &str,
        arguments: &Map<String, Value>,
    ) -> Result<Started, ApiError> {
        self.act(workspace, resource, action, arguments)
    }

    fn poll(&mut self) -> bool {
        let landed = self.land(self.worker.landed());
        // The compatibility service starts on a thread of its own, after the session published
        // its first reading: the pass it wakes reads again, and the reading moves then.
        let started = !self.serving && {
            self.held().by_workspace.clear();
            self.serving = self.reading("").serving;
            self.serving
        };
        landed || started
    }

    fn settle(&mut self) {
        self.land(self.worker.settle());
    }
}
