//! This device's server settings, as the daemon publishes them and applies
//! them: the work it takes from the person's other devices and the services it
//! offers them (`device:server`).
//!
//! The resource is the daemon's because the configuration behind it is: a
//! machine takes work through the server configuration [`keep`](super::keep)
//! reads, which lives above the person's own files. Settings shows the reading
//! and changes it by its actions; the daemon applies each change to that
//! configuration and saves it where it lives, and every view watching the
//! resource reads the new setting.
//!
//! One implementation serves it, and only the daemon has it
//! ([`Published`]): an app attached to the daemon reads and changes the resource
//! there, and an app a desktop session runs reaches the same one through the
//! session, which reads and invokes it on the shell link as that app. What it
//! writes is the same configuration file either way.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};
use tilo_lock::MutexRecover as _;
use tilo_resource::{decode, offer};

pub mod resource;

pub use resource::surface;
use resource::{
    ServerSettings, ServerSettingsAction, ServerSettingsReading, Services, Web, Work, WorkFrom,
    WorkWhen,
};

use tilo_actions::{ActionOutput, ApiError, ResourceSpec};
use tilo_app_host::services::{Caller, PublishedResources, Reading, ResourceWatch};
use tokio::sync::{mpsc, oneshot};

/// Where a device that has no server configuration yet keeps the one its person
/// sets up.
const DEFAULT_CONFIG: &str = super::keep::CONFIG;

/// The resource this module serves.
pub use resource::SERVER;

/// The application whose window shows and changes this device's server
/// settings: the only caller these settings are read and changed for. A device's
/// server configuration decides what its machine runs for the person's other
/// devices, so it is not any app's to read or change.
const SETTINGS_APP: &str = tilo_app_id::apps::SETTINGS;

/// This device's server settings, read from its configuration.
pub struct Served {
    path: PathBuf,
    /// The configuration and the reading as they stand, as the actions and the
    /// reading itself change them.
    current: ServerSettings,
    config: tilo_server_protocol::config::ServerConfig,
    /// Moves with every change of the reading.
    revision: u64,
}

impl Served {
    /// This device's server settings: the configuration it has, or the one it
    /// keeps when its person first changes a setting.
    #[must_use]
    pub fn this_device() -> Self {
        Self::at(super::keep::config().unwrap_or_else(|| PathBuf::from(DEFAULT_CONFIG)))
    }

    /// The settings a device keeps at `path`.
    #[must_use]
    pub fn at(path: PathBuf) -> Self {
        let (config, problem) = match tilo_server_protocol::config::ServerConfig::load(&path) {
            Ok(config) => (config, None),
            Err(tilo_server_protocol::config::ConfigError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                let config = tilo_server_protocol::config::ServerConfig {
                    work: tilo_server_protocol::WorkSetting::none(),
                    ..tilo_server_protocol::config::ServerConfig::default()
                };
                (config, None)
            }
            Err(error) => {
                tracing::warn!(
                    target: "tilo::device",
                    %error,
                    config = %path.display(),
                    "this device's server settings could not be read"
                );
                (
                    tilo_server_protocol::config::ServerConfig {
                        work: tilo_server_protocol::WorkSetting::none(),
                        ..tilo_server_protocol::config::ServerConfig::default()
                    },
                    Some(format!("This device's settings could not be read: {error}")),
                )
            }
        };
        let configured = path.is_file();
        let current = settings_of(&config, configured, problem);
        Self {
            path,
            current,
            config,
            revision: 1,
        }
    }

    /// Name `waiting`, the workspaces this device keeps that list it as taking less work than
    /// its setting gives until one of each one's administrators allows more. Answers whether the
    /// reading changed.
    fn waits_for_admin_in(&mut self, waiting: Vec<String>) -> bool {
        if self.current.waits_for_admin_in == waiting {
            return false;
        }
        self.current.waits_for_admin_in = waiting;
        self.revision = self.revision.wrapping_add(1).max(1);
        true
    }

    /// The reading as it stands.
    #[must_use]
    pub fn reading(&self) -> ServerSettings {
        self.current.clone()
    }

    /// The revision the reading stands at.
    #[must_use]
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The `device:server` resource as it is now.
    fn resource() -> ResourceSpec {
        offer::<ServerSettingsAction>(tilo_resource::typed_resource::<ServerSettingsReading>(
            SERVER,
            "Server settings",
        ))
    }

    /// Apply `action` of the resource with `arguments` to this device's
    /// configuration, and save it where it lives.
    ///
    /// # Errors
    /// The action is unknown, its arguments do not name a setting, or the
    /// configuration could not be saved: the setting stays as it was.
    pub fn apply(&mut self, action: &str, arguments: &Map<String, Value>) -> Result<(), ApiError> {
        let published = [Self::resource()];
        let effect = decode::<ServerSettingsAction>(&published, SERVER, action, arguments)?;
        let mut current = self.current.clone();
        let mut config = self.config.clone();
        match effect {
            ServerSettingsAction::SetWork { work } => {
                let from = WorkFrom::named(&work).ok_or_else(|| {
                    ApiError::InvalidArguments(format!("{work} is no work this device can take"))
                })?;
                current.set_work(from);
                config.work.from = protocol_from(from);
            }
            ServerSettingsAction::SetWorkWhileCharging { on } => {
                current.set_work_while_charging(on);
                config.work.when.charging_only = on;
            }
            ServerSettingsAction::SetWorkRoom { part, percent } => {
                current
                    .set_work_room(&part, percent)
                    .map_err(ApiError::InvalidArguments)?;
                match part.as_str() {
                    "processors" => config.work.when.free_cpu_percent = percent,
                    "memory" => config.work.when.free_memory_percent = percent,
                    _ => {
                        return Err(ApiError::InvalidArguments(format!(
                            "{part} is no part of the machine"
                        )));
                    }
                }
            }
            ServerSettingsAction::SetService { service, on } => {
                let mut services = current.services;
                services
                    .set(&service, on)
                    .map_err(ApiError::InvalidArguments)?;
                current.services = services;
                match service.as_str() {
                    "app_serving" => config.app_serving = on,
                    _ => {
                        return Err(ApiError::InvalidArguments(format!(
                            "{service} is no service of this device"
                        )));
                    }
                }
            }
        }
        current.configured = true;
        current.problem = None;
        config.save(&self.path).map_err(|error| {
            tracing::warn!(
                target: "tilo::device",
                %error,
                config = %self.path.display(),
                "this device's server settings could not be saved"
            );
            ApiError::Failed(format!(
                "This device's settings could not be saved: {error}"
            ))
        })?;
        self.config = config;
        self.current = current;
        self.revision = self.revision.wrapping_add(1).max(1);
        Ok(())
    }
}

/// The reading of `config`.
fn settings_of(
    config: &tilo_server_protocol::config::ServerConfig,
    configured: bool,
    problem: Option<String>,
) -> ServerSettings {
    ServerSettings {
        configured,
        problem,
        waits_for_admin_in: Vec::new(),
        web: Web {
            domain: domain_of(&config.web_tls),
        },
        work: Work {
            from: contract_from(&config.work.from),
            when: WorkWhen {
                charging_only: config.work.when.charging_only,
                free_cpu_percent: config.work.when.free_cpu_percent,
                free_memory_percent: config.work.when.free_memory_percent,
            },
        },
        services: Services {
            app_serving: config.app_serving,
        },
    }
}

/// The domain name the certificate browsers get from this server names, when
/// it names one: the name the configuration's certificate files are for. A
/// certificate the person's own CA issues names none, and only their devices
/// trust it.
fn domain_of(tls: &tilo_server_protocol::config::WebTls) -> Option<String> {
    match tls {
        tilo_server_protocol::config::WebTls::Files { host, .. } => host.clone(),
        tilo_server_protocol::config::WebTls::Local => None,
    }
}

/// The work the person's own devices' and anyone's work is, as the setting
/// names it. Work taken from the workspaces a device names is taken from
/// others too, which is what the setting's "anyone" offers.
fn contract_from(from: &tilo_server_protocol::WorkFrom) -> WorkFrom {
    match from {
        tilo_server_protocol::WorkFrom::Nobody => WorkFrom::Nobody,
        tilo_server_protocol::WorkFrom::OwnDevices => WorkFrom::OwnDevices,
        tilo_server_protocol::WorkFrom::Workspaces(_) | tilo_server_protocol::WorkFrom::Anyone => {
            WorkFrom::Anyone
        }
    }
}

/// The configuration's work from, as [`contract_from`] read it.
fn protocol_from(from: WorkFrom) -> tilo_server_protocol::WorkFrom {
    match from {
        WorkFrom::Nobody => tilo_server_protocol::WorkFrom::Nobody,
        WorkFrom::OwnDevices => tilo_server_protocol::WorkFrom::OwnDevices,
        WorkFrom::Anyone => tilo_server_protocol::WorkFrom::Anyone,
    }
}

/// One app's watch of the resource: where its readings go, and the revision it
/// was last sent.
struct Watch {
    id: ResourceWatch,
    sink: mpsc::UnboundedSender<runtime_collab::wire::Event>,
    revision: u64,
}

/// This device's server settings as the daemon's broker publishes them to the
/// apps attached to it: the reading every view follows, and the actions that
/// change it, applied to the configuration this device keeps.
pub struct Published {
    served: Arc<std::sync::Mutex<Served>>,
    /// The workspaces this device serves, which take a changed work setting at once and sign
    /// it in their addresses ([`tilo_workspace_service::workspaces::Workspaces::take_work`]).
    taking: Option<tilo_workspace_service::workspaces::Workspaces>,
    watches: Arc<std::sync::Mutex<Vec<Watch>>>,
    next_watch: AtomicU64,
}

/// Why a caller may not read or change this device's server settings.
fn refused() -> String {
    "this device's server settings are Settings' to show".to_owned()
}

/// Whether `caller` may read and change this device's server settings. Settings'
/// window is the caller: the setting decides what the machine runs for the
/// person's other devices.
fn granted(caller: &Caller) -> bool {
    caller.app_id == SETTINGS_APP
}

impl Published {
    /// The daemon's view of `served`.
    #[must_use]
    pub fn new(served: Served) -> Self {
        Self {
            served: Arc::new(std::sync::Mutex::new(served)),
            taking: None,
            watches: Arc::default(),
            next_watch: AtomicU64::new(1),
        }
    }

    /// [`Self::new`], handing each change of the work setting to `workspaces`, which this
    /// device serves.
    #[must_use]
    pub fn taking_work_in(
        self,
        workspaces: tilo_workspace_service::workspaces::Workspaces,
    ) -> Self {
        Self {
            taking: Some(workspaces),
            ..self
        }
    }

    /// Hand the work setting to the workspaces this device serves, which sign it in their
    /// addresses where it changed, and name in the reading the ones still waiting for an admin
    /// to allow it. The workspaces read the setting as it is saved when they take it, so a
    /// change made meanwhile is the one taken, and name the waiting ones before the next change
    /// is taken, so the reading ends on the names for the setting as it stands.
    fn take_work(&self) {
        let Some(workspaces) = self.taking.clone() else {
            return;
        };
        let (served, watches) = (Arc::clone(&self.served), Arc::clone(&self.watches));
        tokio::spawn(async move {
            let latest = {
                let served = Arc::clone(&served);
                move || served.lock_recover().config.work.clone()
            };
            let answer = move |waiting| {
                if served.lock_recover().waits_for_admin_in(waiting) {
                    publish(&served, &watches);
                }
            };
            workspaces.take_work(latest, answer).await;
        });
    }

    /// The reading as it stands, encoded for the wire.
    fn encoded(&self) -> (u64, Option<Vec<u8>>) {
        encoded(&self.served)
    }

    /// Send every watcher of the resource the reading as it stands now.
    fn publish(&self) {
        publish(&self.served, &self.watches);
    }
}

/// `served`'s reading as it stands, encoded for the wire.
fn encoded(served: &std::sync::Mutex<Served>) -> (u64, Option<Vec<u8>>) {
    let served = served.lock_recover();
    let reading = serde_json::to_vec(&served.reading()).ok();
    (served.revision(), reading)
}

/// Send each of `watches` `served`'s reading as it stands now.
fn publish(served: &std::sync::Mutex<Served>, watches: &std::sync::Mutex<Vec<Watch>>) {
    let (revision, reading) = encoded(served);
    let mut watches = watches.lock_recover();
    watches.retain_mut(|watch| {
        if watch.revision == revision {
            return true;
        }
        watch.revision = revision;
        watch
            .sink
            .send(runtime_collab::wire::Event::Reading {
                resource: SERVER.to_owned(),
                revision,
                reading: reading.clone(),
            })
            .is_ok()
    });
}

impl PublishedResources for Published {
    fn snapshot(
        &self,
        caller: &Caller,
        resource: &str,
    ) -> oneshot::Receiver<Result<Reading, String>> {
        let (reply, answered) = oneshot::channel();
        let answer = if resource != SERVER {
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
        if resource != SERVER {
            return Err(format!("this device publishes no `{resource}` resource"));
        }
        if !granted(caller) {
            return Err(refused());
        }
        let (revision, reading) = self.encoded();
        let _ = sink.send(runtime_collab::wire::Event::Reading {
            resource: SERVER.to_owned(),
            revision,
            reading,
        });
        let id = ResourceWatch::new(self.next_watch.fetch_add(1, Ordering::Relaxed));
        self.watches
            .lock_recover()
            .push(Watch { id, sink, revision });
        // Whether a workspace still waits for its admins is the workspace's to say, and it may
        // have changed since: read it again for whoever looks now.
        self.take_work();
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
        if resource != SERVER {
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
        if answer.is_ok() {
            self.take_work();
        }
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
#[path = "server_settings_tests.rs"]
mod tests;
