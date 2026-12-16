//! `package-store` — the device's installed packages, and the one implementation of installing
//! one ([`installer`]).

pub mod catalog;
pub mod dev_env;
pub mod integrity;
pub mod interfaces;
pub mod layout;
#[cfg(feature = "lease")]
pub mod lease;
pub mod mounts;
pub mod registry;
pub mod size_limit;
pub mod state;
pub mod system_settings;

#[cfg(feature = "store")]
mod content;
#[cfg(feature = "store")]
pub mod gc;
#[cfg(feature = "store")]
mod image;
#[cfg(feature = "store")]
pub mod installer;
#[cfg(feature = "store")]
pub mod runtime_blobs;
#[cfg(feature = "store")]
pub mod shim;
#[cfg(feature = "store")]
mod store;

pub use catalog::{
    Catalog, CatalogError, Layers, SystemStore, display_name_for_package_id, find_installed,
    list_installed, runs_over_image, runtime_installed,
};
#[cfg(feature = "store")]
pub use image::{
    FleetSource, HOST_SOURCES_FILE, ImageShelf, ImageTrust, MaterializeError, Store,
    check_tool_runtime, local_materialized_tree, local_materialized_tree_in, materialized_tree,
    serves_in_place, tool_runtime,
};
pub use layout::Layout;
pub use registry::{InstalledPackage, Pinning, Registry, RegistryError, TakenOver};
#[cfg(feature = "store")]
pub use store::{
    Admission, DEFAULT_MAX_STORE_BYTES, DiskUsage, InstallSelection, Installed, Orphans,
    PackageStore, Removed,
};
pub use system_settings::SYSTEM_IMAGE_PUBLISHERS_FILE;
pub use tilo_app_package::BlobFetcher;
#[cfg(feature = "store")]
pub use tilo_user_identity::{CertifiedFleet, DeviceCertification};

/// Why a store operation failed.
#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("HOME / XDG_DATA_HOME not set — cannot locate the app store")]
    NoHome,
    #[error("I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("I/O: {operation} {path}: {source}")]
    IoAt {
        operation: &'static str,
        path: std::path::PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(transparent)]
    Registry(#[from] RegistryError),
    #[error("package refused: {0}")]
    Refused(String),
    #[error("image app-store build requires a valid SOURCE_DATE_EPOCH")]
    InvalidImageBuildEpoch,
    #[error("package archive: {0}")]
    Tapp(String),
    #[error("{} payload blob(s) are neither in the archive, in the store, nor fetchable", .0.len())]
    MissingBlobs(Vec<tilo_app_package::BlobHash>),
    /// A package runs the code of another app as it was built with it, and that build is not
    /// here: the install stops before anything is selected.
    #[error(
        "{package} is built with {used} at module {module} and runs that build of it, which this \
         device does not have{why}; {package} is not installed"
    )]
    MissingImport {
        package: String,
        used: String,
        module: tilo_app_package::BlobHash,
        why: String,
    },
    #[error("payload: {0}")]
    Payload(String),
    #[error("content store: {0}")]
    Content(String),
    #[error("selected {id} {version} ({root}), but closing the content store failed: {source}")]
    CommittedSelection {
        id: String,
        version: String,
        root: String,
        source: Box<StoreError>,
    },
    #[error("{0} is not installed")]
    NotInstalled(String),
    #[error("refusing to remove pinned package {0}")]
    Pinned(String),
    #[error("installed package {0} has an unreadable record: {1}")]
    CorruptPackage(String, String),
}

/// An I/O error at `path`, named with what was being done there.
///
/// A store can be shared by more than one account (a device's daemon and a person's session),
/// and then a failure is one account meeting a file the other made. A bare `Permission denied`
/// cannot say which file or which operation, so every store I/O failure names both.
#[cfg(feature = "store")]
pub(crate) fn io_at(
    operation: &'static str,
    path: impl Into<std::path::PathBuf>,
) -> impl FnOnce(std::io::Error) -> StoreError {
    let path = path.into();
    move |source| StoreError::IoAt {
        operation,
        path,
        source,
    }
}

/// Recursive byte sum of every regular file under `path`; 0 when absent.
pub fn tree_size(path: &std::path::Path) -> u64 {
    let mut total = 0u64;
    let mut stack = vec![path.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(entry.path());
            } else if meta.is_file() {
                total = total.saturating_add(meta.len());
            }
        }
    }
    total
}
