//! Process-host identity and saved-view profile helpers shared by mounted windows and the session.

use super::InstanceId;
use super::LaunchError;
use super::MemberId;
use crate::application_view::{InstanceViewStore, SavedInstanceView, validate_identity};
use crate::resource::DocumentCheckout;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::rc::Rc;

const DEVICE_ID_FILE: &str = ".tilo-device-id";

/// The workspace's store over this process's connection to Tilo on the device.
fn connected_documents() -> Result<Rc<dyn crate::resource::DocumentPort>, LaunchError> {
    #[cfg(feature = "broker-transport")]
    if let Some(port) = crate::resource::ConnectionDocuments::connected() {
        return Ok(Rc::new(port));
    }
    Err(LaunchError::NotConnected)
}

/// Whether this process is the session's own lock screen: a surface the session starts before
/// the person's services, which shows whether or not they answer yet.
fn lock_surface() -> bool {
    std::env::var("TILO_SURFACE_LOCK").is_ok_and(|value| {
        let value = value.trim();
        value == "1" || value.eq_ignore_ascii_case("true")
    })
}

/// Connection probe for a native process launched by Tilo.
pub struct NativeProcess;

impl NativeProcess {
    /// Whether this process holds the connection to Tilo on the device: one the launcher handed
    /// it, or the session's for a surface.
    #[must_use]
    pub fn connected() -> bool {
        connected_documents().is_ok()
    }
}

fn trimmed(value: Option<&String>) -> Option<String> {
    value
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

fn launched_workspace() -> Option<String> {
    trimmed(
        tilo_process_services::process::environment()
            .identity
            .workspace_id
            .as_ref(),
    )
}

#[derive(Default)]
pub(crate) struct NativeProcessEnvironment {
    package_id: Option<String>,
    surface: Option<PathBuf>,
    surface_hash: Option<String>,
    quick_app_id: Option<String>,
    workspace_id: Option<String>,
    continuity_instance: Option<String>,
    xdg_data_home: Option<PathBuf>,
    local_app_data: Option<PathBuf>,
    user_profile: Option<PathBuf>,
    home: Option<PathBuf>,
}

#[allow(
    clippy::struct_field_names,
    reason = "each field names an external identity"
)]
pub(crate) struct ResolvedNativeProcessHost {
    pub(crate) package_id: String,
    pub(crate) device_id: String,
    pub(crate) workspace_id: Option<String>,
    pub(crate) instance_id: InstanceId,
}

impl NativeProcessEnvironment {
    pub(crate) fn capture() -> Self {
        fn string(name: &str) -> Option<String> {
            std::env::var(name)
                .ok()
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        }
        fn path(name: &str) -> Option<PathBuf> {
            std::env::var_os(name)
                .filter(|value| !value.is_empty())
                .map(PathBuf::from)
        }
        Self {
            package_id: string("TILO_PACKAGE_ID"),
            surface: path(tilo_ui::app_surface::SURFACE_FILE_ENV),
            surface_hash: string(tilo_ui::app_surface::SURFACE_HASH_ENV),
            quick_app_id: string("QUICK_APP_ID"),
            workspace_id: launched_workspace(),
            continuity_instance: string("TILO_CONTINUITY_INSTANCE"),
            xdg_data_home: path("XDG_DATA_HOME"),
            local_app_data: path("LOCALAPPDATA"),
            user_profile: path("USERPROFILE"),
            home: path("HOME"),
        }
    }

    pub(crate) fn resolve(
        self,
        app_id: &str,
        author: &MemberId,
    ) -> Result<ResolvedNativeProcessHost, LaunchError> {
        let package_id = self
            .package_id
            .as_deref()
            .or(self.quick_app_id.as_deref())
            .map_or_else(|| app_id.to_owned(), str::to_owned);
        if package_id != app_id {
            return Err(LaunchError::BindingMismatch);
        }
        if let Some(file) = &self.surface {
            let named = |error: String| {
                LaunchError::Operation(format!("surface {}: {error}", file.display()))
            };
            let bytes = tilo_files::file_at(file)
                .and_then(|(dir, name)| tilo_files::blocking::read(&dir, &name))
                .map_err(|error| named(error.to_string()))?;
            let hash = self.surface_hash.as_deref().ok_or_else(|| {
                named(format!(
                    "named without {}",
                    tilo_ui::app_surface::SURFACE_HASH_ENV
                ))
            })?;
            tilo_ui::app_surface::register_named(app_id, &bytes, hash).map_err(named)?;
        }
        let profile_root = self.persistent_profile_root()?;
        let device_id = persistent_device_id(&profile_root)?;
        let launched = if lock_surface() {
            None
        } else {
            launcher_workspace(self.workspace_id.as_deref(), author)?
        };
        let instance_id = self.continuity_instance.map_or_else(
            || Ok(stable_instance_id(&package_id)),
            |value| {
                value.parse::<u64>().map_err(|_| {
                    LaunchError::Operation("invalid launcher continuation identity".into())
                })
            },
        )?;
        Ok(ResolvedNativeProcessHost {
            package_id,
            device_id,
            workspace_id: launched.map(|(workspace, _)| workspace),
            instance_id,
        })
    }

    fn persistent_profile_root(&self) -> Result<PathBuf, LaunchError> {
        let root = self
            .xdg_data_home
            .clone()
            .or_else(|| cfg!(windows).then(|| self.local_app_data.clone()).flatten())
            .or_else(|| {
                cfg!(windows)
                    .then(|| {
                        self.user_profile
                            .as_ref()
                            .map(|profile| profile.join("AppData/Local"))
                    })
                    .flatten()
            })
            .or_else(|| self.home.as_ref().map(|home| home.join(".local/share")))
            .ok_or_else(|| {
                LaunchError::Operation("no persistent application data directory".into())
            })?;
        if !root.is_absolute() {
            return Err(LaunchError::Operation(
                "application data directory must be absolute".into(),
            ));
        }
        Ok(root)
    }
}

fn launcher_workspace(
    workspace: Option<&str>,
    author: &MemberId,
) -> Result<Option<(String, bool)>, LaunchError> {
    match workspace {
        Some(value) => {
            let id = uuid::Uuid::parse_str(value).map_err(|_| {
                LaunchError::Operation("invalid launcher workspace identity".into())
            })?;
            Ok(Some((id.to_string(), true)))
        }
        None => Ok(author
            .as_person()
            .and_then(tilo_member_types::PersonId::root)
            .map(|root| (collab_types::person_workspace(&root).to_string(), false))),
    }
}

/// One app's windows on this device in one workspace, as the trusted host opens them from outside
/// the app's sandbox: the same device identity, workspace and saved views `MountIdentity` resolves
/// inside it.
pub struct NativeProfile {
    port: Option<Rc<dyn crate::resource::DocumentPort>>,
    views: InstanceViewStore,
    device_id: String,
    workspace_id: Option<String>,
}

impl NativeProfile {
    pub fn open(
        profile_root: &Path,
        workspace: Option<&str>,
        app_id: &str,
        port: Option<Rc<dyn crate::resource::DocumentPort>>,
    ) -> Result<Self, LaunchError> {
        if !profile_root.is_absolute() {
            return Err(LaunchError::Operation(
                "application data directory must be absolute".into(),
            ));
        }
        let workspace_id = workspace
            .map(|value| {
                uuid::Uuid::parse_str(value)
                    .map(|id| id.to_string())
                    .map_err(|_| {
                        LaunchError::Operation("invalid launcher workspace identity".into())
                    })
            })
            .transpose()?;
        let device_id = persistent_device_id(profile_root)?;
        let views = match &workspace_id {
            Some(workspace) => InstanceViewStore::new(port.clone(), app_id, &device_id, workspace),
            None => InstanceViewStore::of_no_workspace(app_id, &device_id),
        }
        .map_err(LaunchError::Restore)?;
        Ok(Self {
            port,
            views,
            device_id,
            workspace_id,
        })
    }

    pub fn port(&self) -> Option<&Rc<dyn crate::resource::DocumentPort>> {
        self.port.as_ref()
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub fn workspace_id(&self) -> Option<&str> {
        self.workspace_id.as_deref()
    }

    pub fn saved_view(
        &self,
        instance: InstanceId,
    ) -> Result<Option<SavedInstanceView>, LaunchError> {
        self.views.load(instance).map_err(LaunchError::Restore)
    }

    pub fn adopt_view(
        &self,
        view: &SavedInstanceView,
        instance: InstanceId,
        record: &DocumentCheckout,
    ) -> Result<(), LaunchError> {
        let Some(workspace_id) = self.workspace_id.clone() else {
            return Ok(());
        };
        let adopted = SavedInstanceView {
            device_id: self.device_id.clone(),
            workspace_id,
            instance_id: instance,
            document_id: record.id.as_str().to_owned(),
            resource_type: record.kind.as_str().to_owned(),
            ..view.clone()
        };
        self.views.save(&adopted).map_err(LaunchError::Restore)
    }
}

fn stable_instance_id(app_id: &str) -> InstanceId {
    let mut hasher = fnv::FnvHasher::default();
    std::hash::Hasher::write(&mut hasher, app_id.as_bytes());
    std::hash::Hasher::finish(&hasher)
}

fn persistent_device_id(profile_root: &Path) -> Result<String, LaunchError> {
    let path = profile_root.join(DEVICE_ID_FILE);
    match std::fs::read_to_string(&path) {
        Ok(value) => return validate_device_id(&value),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(LaunchError::Operation(format!(
                "reading {}: {error}",
                path.display()
            )));
        }
    }
    std::fs::create_dir_all(profile_root).map_err(|error| {
        LaunchError::Operation(format!("creating {}: {error}", profile_root.display()))
    })?;
    let generated = format!("device-{}", uuid::Uuid::new_v4());
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    let written = match options.open(&path) {
        Ok(mut file) => file
            .write_all(generated.as_bytes())
            .and_then(|()| file.write_all(b"\n"))
            .and_then(|()| file.sync_all())
            .and_then(|()| tilo_files::native::atomic::sync_directory(profile_root)),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => Ok(()),
        Err(error) => {
            return Err(LaunchError::Operation(format!(
                "creating {}: {error}",
                path.display()
            )));
        }
    };
    if let Err(error) = written {
        let _ = std::fs::remove_file(&path);
        return Err(LaunchError::Operation(format!(
            "writing {}: {error}",
            path.display()
        )));
    }
    let value = std::fs::read_to_string(&path)
        .map_err(|error| LaunchError::Operation(format!("reading {}: {error}", path.display())))?;
    validate_device_id(&value)
}

fn validate_device_id(value: &str) -> Result<String, LaunchError> {
    let value = value.trim().to_owned();
    validate_identity(&value).map_err(LaunchError::Restore)?;
    if value
        .strip_prefix("device-")
        .is_none_or(|id| uuid::Uuid::parse_str(id).is_err())
    {
        return Err(LaunchError::Operation(
            "stored native device identity is malformed".into(),
        ));
    }
    Ok(value)
}
