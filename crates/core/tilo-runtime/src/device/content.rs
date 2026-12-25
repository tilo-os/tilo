//! The record content a workspace's documents reference, on the workspace
//! service's links: the profile's content store, and the workspaces the
//! service holds.
//!
//! The routing itself is the workspace service's ([`tilo_workspace_service::content`]);
//! what a profile adds is where its content is kept — the profile's own
//! content store, reached through the scope a record's content lives under.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use tilo_fs_client::blobs::{BlobClient, BlobError, ReadOutcome};
use tilo_lock::MutexRecover as _;

use tilo_workspace_service::content::{ContentScope, ContentShelf, RouteContent, routes_content};
use tilo_workspace_service::files::socket::Daemons;

/// The app a workspace's files are the records of.
const FILES_APP: &str = fs_protocol::tree::FILES_APP;

use super::workspaces::ServiceWorkspaces;

/// The profile's content store, read and written as the desktop session
/// reaches its own: through the scope a record's content lives under.
///
/// It holds one connection to the store and the scoped client of each record scope on it. A
/// client is a connection with a thread of its own: made afresh for every read and keep, each
/// cost a connect, a thread and three round trips, and a workspace whose files land asks this
/// shelf thousands of times in a minute, a member's asks for what it holds among them.
struct ProfileShelf {
    socket: std::path::PathBuf,
    connection: Mutex<Option<Connection>>,
    /// The files daemons mounting this device's workspaces: the store a mount's file bytes are
    /// kept in, asked before the profile's own.
    files: Arc<Daemons>,
}

/// One connection to the profile's content store, and the scopes opened on it.
struct Connection {
    session: BlobClient,
    scopes: HashMap<ContentScope, BlobClient>,
}

/// Scopes one connection keeps open at once; past it, they are opened again as they are used.
const OPEN_SCOPES: usize = 64;

impl ProfileShelf {
    fn new(socket: &Path, files: Arc<Daemons>) -> Self {
        Self {
            socket: socket.to_path_buf(),
            connection: Mutex::new(None),
            files,
        }
    }

    /// `call` on `scope`'s client. A connection the store closed is made again, once.
    fn on<T>(
        &self,
        scope: &ContentScope,
        call: impl Fn(&BlobClient) -> Result<T, BlobError>,
    ) -> Result<T, BlobError> {
        match call(&self.scoped(scope)?) {
            Err(BlobError::Disconnected(_)) => {
                self.connection.lock_recover().take();
                call(&self.scoped(scope)?)
            }
            answered => answered,
        }
    }

    fn scoped(&self, scope: &ContentScope) -> Result<BlobClient, BlobError> {
        let mut guard = self.connection.lock_recover();
        let connection = match &mut *guard {
            Some(connection) => connection,
            None => guard.insert(Connection {
                session: BlobClient::connect_session(&self.socket)?,
                scopes: HashMap::new(),
            }),
        };
        if let Some(scoped) = connection.scopes.get(scope) {
            return Ok(scoped.clone());
        }
        let scoped = connection.session.scope(&scope.workspace, &scope.app)?;
        if connection.scopes.len() >= OPEN_SCOPES {
            connection.scopes.clear();
        }
        connection.scopes.insert(scope.clone(), scoped.clone());
        drop(guard);
        Ok(scoped)
    }
}

impl ContentShelf for ProfileShelf {
    fn read(&self, scope: &ContentScope, hash: &str) -> Option<Vec<u8>> {
        if scope.app == FILES_APP
            && let Some(bytes) = self.files.read(&scope.workspace, hash)
        {
            return Some(bytes);
        }
        let outcome = self
            .on(scope, |scoped| {
                if !scoped.has(hash)? {
                    return Ok(None);
                }
                scoped.read_all(hash).map(Some)
            })
            .ok()??;
        match outcome {
            ReadOutcome::Ready { bytes, .. } => Some(bytes),
            ReadOutcome::Pending | ReadOutcome::Unavailable => None,
        }
    }

    fn keep(&self, scope: &ContentScope, hash: &str, bytes: &[u8]) -> Result<(), String> {
        if scope.app == FILES_APP && self.files.serves(&scope.workspace) {
            return self.files.keep(&scope.workspace, hash, bytes);
        }
        let kept = self
            .on(scope, |scoped| {
                scoped.put(bytes, "application/octet-stream")
            })
            .map_err(|error| error.to_string())?;
        if kept.hash == hash {
            Ok(())
        } else {
            Err("the content store keeps these bytes under another address".into())
        }
    }

    fn has(&self, scope: &ContentScope, hash: &str) -> bool {
        self.on(scope, |scoped| scoped.has(hash)).unwrap_or(false)
    }

    fn size(&self, scope: &ContentScope, hash: &str) -> Option<u64> {
        if let Some(size) = self.on(scope, |scoped| scoped.size(hash)).ok().flatten() {
            return Some(size);
        }
        // A mount of the workspace may keep it where the profile's store does not:
        // content put there before this device's store was reached.
        if scope.app == FILES_APP
            && let Some(bytes) = self.files.read(&scope.workspace, hash)
        {
            return Some(u64::try_from(bytes.len()).unwrap_or(u64::MAX));
        }
        None
    }

    fn read_range(
        &self,
        scope: &ContentScope,
        hash: &str,
        offset: u64,
        len: usize,
    ) -> Option<Vec<u8>> {
        let max_len = u32::try_from(len).unwrap_or(u32::MAX);
        match self.on(scope, |scoped| scoped.read(hash, offset, max_len)) {
            Ok(ReadOutcome::Ready { bytes, .. }) => return Some(bytes),
            Ok(ReadOutcome::Pending | ReadOutcome::Unavailable) => {}
            Err(error) => {
                tracing::warn!(%hash, %error, "content store range read failed");
            }
        }
        if scope.app == FILES_APP {
            let bytes = self.files.read(&scope.workspace, hash)?;
            let start = usize::try_from(offset)
                .unwrap_or(usize::MAX)
                .min(bytes.len());
            let end = start.saturating_add(len).min(bytes.len());
            return bytes.get(start..end).map(<[u8]>::to_vec);
        }
        None
    }

    fn keep_file(
        &self,
        scope: &ContentScope,
        hash: &str,
        path: &std::path::Path,
        size: u64,
    ) -> Result<(), String> {
        let owned = path.to_owned();
        let kept = self
            .on(scope, |scoped| {
                let mut file = std::fs::File::open(&owned)
                    .map_err(|error| BlobError::Input(error.to_string()))?;
                scoped.put_file(&mut file)
            })
            .map_err(|error| error.to_string())?;
        if kept.hash == hash && kept.len == size {
            Ok(())
        } else {
            Err("the store kept other content than the file's address names".to_owned())
        }
    }
}

/// A window may have been handed the filesystem daemon's document media while the
/// workspace keeps its puts on the profile. Read with the same app capability the
/// launcher gave that window, scoped to the app and workspace the broker attested.
#[cfg(target_os = "linux")]
pub(super) fn puts_from_apps(
    shelf: Arc<dyn ContentShelf>,
    socket: std::path::PathBuf,
) -> Arc<dyn tilo_broker_core::services::ContentStoreServices> {
    tilo_workspace_service::content::shelf_puts_from(shelf, move |scope, hash| {
        let stream = crate::host::connect_blobs(&socket, &scope.app, &scope.workspace)
            .ok_or("the app's document media service is unavailable")?;
        let outcome = BlobClient::from_app_stream(stream)
            .and_then(|client| client.read_all(hash))
            .map_err(|error| error.to_string())?;
        match outcome {
            ReadOutcome::Ready { bytes, .. } => Ok(Some(bytes)),
            ReadOutcome::Pending | ReadOutcome::Unavailable => Ok(None),
        }
    })
}

/// The profile's record-content service: its content store, served on
/// `blob_socket`, the stores of the files daemons in `files`, and the workspaces the workspace
/// service holds.
pub(super) fn document_content(
    workspaces: &Arc<ServiceWorkspaces>,
    blob_socket: &Path,
    files: Arc<Daemons>,
) -> Arc<RouteContent> {
    let shelf: Arc<dyn ContentShelf> = Arc::new(ProfileShelf::new(blob_socket, files));
    record_content_on(workspaces, shelf)
}

/// The record-content service of `workspaces`' workspaces over `shelf`.
pub(super) fn record_content_on(
    workspaces: &Arc<ServiceWorkspaces>,
    shelf: Arc<dyn ContentShelf>,
) -> Arc<RouteContent> {
    let served = routes_content(workspaces.copies(), Arc::clone(&shelf));
    workspaces.install_content(&served.content, shelf);
    workspaces.install_keeper(Arc::clone(&served.keeper));
    // Nothing asks again on a clock: a want no device kept is asked once more
    // when a holder or a link moves, and a piece asked for on a live link is
    // answered.
    served.content
}

#[cfg(all(test, target_os = "linux"))]
#[test]
#[allow(
    clippy::unwrap_used,
    reason = "a failed connection or transfer fails the test"
)]
fn a_window_can_answer_a_file_from_separate_document_media() {
    use crate::profile::MediaHost;
    use tilo_broker_core::services::CONTENT_PUT_SCOPE;

    let home = tempfile::tempdir().unwrap();
    let dir = home.path();
    let profile = dir.join("profile.sock");
    let media = dir.join("media.sock");
    let _profile = MediaHost::start(&dir.join("profile"), &profile).unwrap();
    let _media = MediaHost::start(&dir.join("media"), &media).unwrap();
    let shelf = Arc::new(ProfileShelf::new(&profile, Arc::new(Daemons::default())));
    let put = ContentScope {
        workspace: "studio".into(),
        app: CONTENT_PUT_SCOPE.into(),
    };
    let app = "so.tilo.notes";
    let stream = crate::host::connect_blobs(&media, app, &put.workspace).unwrap();
    let window = BlobClient::from_app_stream(stream).unwrap();
    let bytes = b"# Trip\n\nPack lunch";
    let hash = window.put(bytes, "text/markdown").unwrap().hash;
    let store = puts_from_apps(shelf.clone(), media);
    assert!(!store.holds(&put.workspace, &hash));
    assert!(!store.hand_over("elsewhere", app, &hash).unwrap());
    assert!(store.hand_over(&put.workspace, app, &hash).unwrap());
    assert_eq!(shelf.read(&put, &hash).unwrap(), bytes);

    let offline = puts_from_apps(shelf, dir.join("offline.sock"));
    assert!(offline.hand_over(&put.workspace, app, &hash).unwrap());
    let fresh = window.put(b"Another file", "text/plain").unwrap().hash;
    let error = offline.hand_over(&put.workspace, app, &fresh).unwrap_err();
    assert_eq!(error, "the app's document media service is unavailable");
    assert!(!offline.holds(&put.workspace, &fresh));
}
