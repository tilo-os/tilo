//! What every host of a runtime profile does the same way: prepare the
//! profile's private directories and environment, hold the profile
//! exclusively and serve its apps their document media.

use crate::host;
use std::{
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

/// What fetches content this device does not keep, when a session asks for it.
pub type FetchContent = Arc<dyn Fn(&tilo_fs_client::blobs::BlobScope, &str) + Send + Sync>;

/// Create the profile's private directories and answer the environment its
/// services start with. This does not mutate process-global state: the native
/// executable applies the returned values at its single-threaded startup
/// boundary.
///
/// The device's key and certificates are not the profile's: they are in the one layout
/// [`collaboration_identity_root`](tilo_identity::provisioning::collaboration_identity_root)
/// names, Tilo's system tree on Tilo OS and the profile's data directory elsewhere.
pub(crate) fn prepare_environment(profile: &Path) -> io::Result<[(&'static str, PathBuf); 4]> {
    if !profile.is_absolute() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "profile path must be absolute",
        ));
    }
    tilo_files::native::private::directory(profile)?;
    let paths = environment(profile);
    for (_, path) in &paths {
        tilo_files::native::private::directory(path)?;
    }
    Ok(paths)
}

/// The directories inside the profile the runtime's services keep their state
/// in, as the environment names them.
pub(crate) fn environment(profile: &Path) -> [(&'static str, PathBuf); 4] {
    [
        ("XDG_CONFIG_HOME", profile.join("config")),
        ("XDG_DATA_HOME", profile.join("data")),
        ("XDG_CACHE_HOME", profile.join("cache")),
        (
            "XDG_STATE_HOME",
            profile.join(tilo_device_identity::login::daemon::PROFILE_STATE),
        ),
    ]
}

/// Hold `root` exclusively for this process, recording the owner so a
/// second start can name it.
pub fn lock(root: &Path) -> io::Result<advisory_lock::FileLock> {
    tilo_files::native::private::directory(root)?;
    let lock_path = root.join("runtime.lock");
    let lock = advisory_lock::FileLock::try_exclusive(host::private_file(&lock_path)?).map_err(
        |error| match error {
            advisory_lock::TryLockError::WouldBlock => {
                let owner = advisory_lock::owner_pid(&lock_path)
                    .map(|pid| format!(" by process {pid}"))
                    .unwrap_or_default();
                io::Error::new(
                    io::ErrorKind::WouldBlock,
                    format!("runtime profile {} is in use{owner}", root.display()),
                )
            }
            advisory_lock::TryLockError::Error(error) => error,
        },
    )?;
    lock.resource_owner()?;
    Ok(lock)
}

/// Serves the host's apps their document media: the filesystem daemon's
/// content store and capability, on the host's private profile.
pub struct MediaHost {
    store: Arc<tilo_fs::ContentStore>,
    /// The store's serving side, as a session's ask for content this device lacks reaches it.
    media: Arc<tilo_fs::document_media::DocumentMedia>,
    _server: std::thread::JoinHandle<()>,
    runtime: Option<tokio::runtime::Runtime>,
}

impl MediaHost {
    /// Open the content store at `content` and serve it on `socket`.
    pub fn start(content: &Path, socket: &Path) -> io::Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("tilo-media")
            .enable_all()
            .build()?;
        let store = Arc::new(
            runtime
                .block_on(tilo_fs::ContentStore::open(content))
                .map_err(io::Error::other)?,
        );
        let media = tilo_fs::document_media::DocumentMedia::new(Arc::clone(&store));
        let server = {
            let _entered = runtime.enter();
            tilo_fs::document_media::serve_socket(socket, Arc::clone(&media))
                .map_err(io::Error::other)?
        };
        Ok(Self {
            store,
            media,
            _server: server,
            runtime: Some(runtime),
        })
    }

    /// The content store, which the profile's workspace files share.
    pub fn store(&self) -> Arc<tilo_fs::ContentStore> {
        Arc::clone(&self.store)
    }

    /// Answer a session's ask for content this device does not keep through `fetch` from now on:
    /// the profile's record content, which asks the workspace's other devices and keeps what they
    /// answer on this store, where the session's next read finds it.
    pub fn fetch_content_through(&self, fetch: FetchContent) {
        self.media.fetch_through(fetch);
    }

    /// Seal the parts a session keeps under keys derived from the members' secret `secrets`
    /// answers for a scope's workspace from now on, so the same bytes kept twice are one item:
    /// the workspace's keys stay in the daemon, which seals for its sessions.
    pub fn seal_content_with(&self, secrets: tilo_fs::document_media::ContentSecrets) {
        self.media.seal_with(secrets);
    }
}

/// How long a media host that ends may take to close its store.
const CLOSING_MEDIA: std::time::Duration = std::time::Duration::from_secs(10);

impl Drop for MediaHost {
    /// Release the store's database so the profile can be served again in
    /// this process; the server thread then only answers with errors.
    fn drop(&mut self) {
        let Some(runtime) = self.runtime.take() else {
            return;
        };
        let store = Arc::clone(&self.store);
        crate::device::serve::ending_step(
            None,
            "the media host's store",
            CLOSING_MEDIA,
            move || {
                if let Err(error) = runtime.block_on(store.shutdown()) {
                    tracing::warn!(%error, "the media host's store did not close cleanly");
                }
                runtime.shutdown_background();
            },
        );
    }
}

/// The content service of one workspace, read as each app reads it.
pub struct BlobMedia {
    blob_socket: std::path::PathBuf,
    /// The workspace whose apps' content is read: the person's, asked when it is read.
    workspace: Box<dyn Fn() -> io::Result<String> + Send + Sync>,
}

impl BlobMedia {
    #[must_use]
    pub fn new(
        blob_socket: &Path,
        workspace: Box<dyn Fn() -> io::Result<String> + Send + Sync>,
    ) -> Self {
        Self {
            blob_socket: blob_socket.to_path_buf(),
            workspace,
        }
    }
}

impl tilo_mcp::MediaReader for BlobMedia {
    fn read(&self, app_id: &str, hash: &str) -> io::Result<Option<Vec<u8>>> {
        read_media(&self.blob_socket, &(self.workspace)()?, app_id, hash)
    }
}

/// Read document media an app in `workspace` stored, through the same scoped
/// capability the app holds.
/// # Errors
/// Returns connection errors; `Ok(None)` when the content is not readable.
pub fn read_media(
    blob_socket: &Path,
    workspace: &str,
    app_id: &str,
    hash: &str,
) -> io::Result<Option<Vec<u8>>> {
    use tilo_fs_client::blobs::{BlobClient, ReadOutcome};
    let session = BlobClient::connect_session(blob_socket).map_err(io::Error::other)?;
    let scoped = session.scope(workspace, app_id).map_err(io::Error::other)?;
    match scoped.read_all(hash).map_err(io::Error::other)? {
        ReadOutcome::Ready { bytes, .. } => Ok(Some(bytes)),
        ReadOutcome::Pending | ReadOutcome::Unavailable => Ok(None),
    }
}
