use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;

use tilo_fs_client::blobs::{
    BlobActor, BlobError, BlobRef, BlobScope, MAX_BLOB_BYTES, MAX_PUT_CHUNK, MAX_READ_CHUNK,
    PublicRead, ReadOutcome, UPLOAD_PIECE, UPLOAD_PIECES_IN_FLIGHT, read_handoff, valid_hash,
};
use tilo_fs_client::connection::{Capabilities, ServeObject, refuse_connected, serve_connected};
use tilo_fs_client::wire::{FsReply, FsRequest};

mod access;
pub use access::{BlobAccess, DeviceAccounts, PeerOf, peer_account};

const HANDOFF_TIMEOUT: Duration = Duration::from_secs(5);

/// The pieces of one streamed upload, in order, as the uploader writes them.
/// The stream ends (`None`) only once the uploader finished; a dropped upload
/// or a refused write makes the next piece an error, so a backend that stops at
/// the first error stores nothing of it.
pub struct BlobChunks {
    pieces: tokio::sync::mpsc::Receiver<Option<Vec<u8>>>,
    ended: bool,
}

#[derive(Clone)]
pub struct BlobChunkSender {
    pieces: tokio::sync::mpsc::Sender<Option<Vec<u8>>>,
}

impl BlobChunks {
    pub fn channel(in_flight: usize) -> (BlobChunkSender, Self) {
        let (sender, pieces) = tokio::sync::mpsc::channel(in_flight.max(1));
        (
            BlobChunkSender { pieces: sender },
            Self {
                pieces,
                ended: false,
            },
        )
    }

    pub fn poll_next(&mut self, cx: &mut Context<'_>) -> Poll<Option<io::Result<Vec<u8>>>> {
        if self.ended {
            return Poll::Ready(None);
        }
        let Poll::Ready(piece) = self.pieces.poll_recv(cx) else {
            return Poll::Pending;
        };
        Poll::Ready(match piece {
            Some(Some(piece)) => Some(Ok(piece)),
            Some(None) => {
                self.ended = true;
                None
            }
            None => {
                self.ended = true;
                Some(Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "the upload ended before it finished",
                )))
            }
        })
    }

    pub async fn next(&mut self) -> Option<io::Result<Vec<u8>>> {
        std::future::poll_fn(|cx| self.poll_next(cx)).await
    }
}

impl BlobChunkSender {
    pub async fn send(&self, piece: Vec<u8>) -> Result<(), BlobError> {
        self.pieces
            .send(Some(piece))
            .await
            .map_err(|_| BlobError::Refused("the store stopped reading the upload".into()))
    }

    pub async fn finish(self) -> Result<(), BlobError> {
        self.pieces
            .send(None)
            .await
            .map_err(|_| BlobError::Refused("the store stopped reading the upload".into()))
    }
}

pub type BlobFuture<T> = Pin<Box<dyn Future<Output = T> + Send + 'static>>;

pub trait BlobBackend: Send + Sync + 'static {
    fn put(
        self: Arc<Self>,
        scope: BlobScope,
        bytes: Vec<u8>,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>>;
    /// Store content that arrives in pieces: the backend consumes `chunks` as they
    /// come and never holds all of them.
    fn put_stream(
        self: Arc<Self>,
        scope: BlobScope,
        chunks: BlobChunks,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>>;
    /// Store a file's content that arrives in pieces, with no document-media
    /// bound: a transfer carries a file, which is a file record's content and
    /// not an app's media item. Kept as [`Self::put_stream`] does by default.
    fn put_file_stream(
        self: Arc<Self>,
        scope: BlobScope,
        chunks: BlobChunks,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>> {
        self.put_stream(scope, chunks, mime)
    }
    /// Seal and keep a record's part that arrives in pieces: under a key the members' secret of
    /// the scope's workspace derives from the bytes when this device holds it, so the same bytes
    /// kept twice are one item, and a fresh key otherwise. Answers the sealed reference, whose
    /// `len` is the plaintext's. A backend that seals nothing refuses.
    fn put_sealed_stream(
        self: Arc<Self>,
        scope: BlobScope,
        chunks: BlobChunks,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>> {
        let _ = (scope, chunks, mime);
        Box::pin(async { Err(BlobError::Refused("this store seals nothing".into())) })
    }
    fn read(
        self: Arc<Self>,
        scope: BlobScope,
        hash: String,
        offset: u64,
        max_len: u32,
    ) -> BlobFuture<ReadOutcome>;
    fn has(self: Arc<Self>, scope: BlobScope, hash: String) -> BlobFuture<bool>;
    fn size(self: Arc<Self>, scope: BlobScope, hash: String) -> BlobFuture<Option<u64>>;

    fn public_keep(
        self: Arc<Self>,
        scope: BlobScope,
        name: String,
    ) -> BlobFuture<Result<(), BlobError>> {
        let _ = (scope, name);
        Box::pin(async { Err(no_public_content()) })
    }

    fn public_release(
        self: Arc<Self>,
        scope: BlobScope,
        name: String,
    ) -> BlobFuture<Result<(), BlobError>> {
        let _ = (scope, name);
        Box::pin(async { Err(no_public_content()) })
    }

    fn public_read(
        self: Arc<Self>,
        name: String,
        offset: u64,
        max_len: u32,
    ) -> BlobFuture<Result<PublicRead, BlobError>> {
        let _ = (name, offset, max_len);
        Box::pin(async { Err(no_public_content()) })
    }

    fn refresh_public(self: Arc<Self>) -> BlobFuture<u32> {
        Box::pin(async { 0 })
    }

    /// A session asked for `hash` of `scope`, which this device does not keep: a backend that can
    /// fetch it from elsewhere starts now, and the session reads it again once it is here. Only a
    /// session's own ask reaches this; an app's read of what its workspace lacks does not, since
    /// an app asks for content through its record's route instead. Called on a blocking thread,
    /// off the connection a session is served on.
    fn fetching(&self, scope: &BlobScope, hash: &str) {
        let _ = (scope, hash);
    }
}

fn no_public_content() -> BlobError {
    BlobError::Refused("this device keeps no public content".into())
}

/// Serve `listener` on a thread of its own, each connection opening the workspaces `access`
/// lets the account at its other end open.
pub fn spawn_blob_server(
    listener: tilo_socket::Listener,
    backend: Arc<dyn BlobBackend>,
    access: Arc<dyn BlobAccess>,
    runtime: tokio::runtime::Handle,
) -> io::Result<std::thread::JoinHandle<()>> {
    spawn_blob_server_seen_by(listener, backend, (access, peer_account), runtime)
}

/// [`spawn_blob_server`], each connection's account read by `peer_of`: the kernel's word in
/// [`spawn_blob_server`], a test's stand-in for an account it cannot be.
pub fn spawn_blob_server_seen_by(
    listener: tilo_socket::Listener,
    backend: Arc<dyn BlobBackend>,
    (access, peer_of): (Arc<dyn BlobAccess>, PeerOf),
    runtime: tokio::runtime::Handle,
) -> io::Result<std::thread::JoinHandle<()>> {
    std::thread::Builder::new()
        .name("fs-blobs".into())
        .spawn(move || {
            let local_runtime = match tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    eprintln!("document media server could not start: {error}");
                    return;
                }
            };
            local_runtime.block_on(async move {
                let listener = match tilo_socket::tokio::listener(listener) {
                    Ok(listener) => listener,
                    Err(error) => {
                        eprintln!("document media socket unusable: {error}");
                        return;
                    }
                };
                loop {
                    let stream = match listener.accept().await {
                        Ok((stream, _)) => stream,
                        Err(error) => {
                            eprintln!("document media accept failed: {error}");
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            continue;
                        }
                    };
                    // Read before a byte of the peer's: the account is the kernel's word, never
                    // what the connection says of itself.
                    let uid = match peer_of(&stream) {
                        Ok(uid) => uid,
                        Err(error) => {
                            eprintln!("document media connection of an unknown account: {error}");
                            continue;
                        }
                    };
                    let caller = Caller::new(uid, &access);
                    let backend = Arc::clone(&backend);
                    let runtime = runtime.clone();
                    tokio::spawn(async move {
                        if let Err(error) = serve_connection(stream, caller, backend, runtime).await
                        {
                            eprintln!("document media connection closed: {error}");
                        }
                    });
                }
            });
        })
}

/// The account a connection comes from, and what decides which workspaces it opens.
#[derive(Clone)]
struct Caller {
    /// The kernel's word for it; `None` on a connection only this server's account can make.
    uid: Option<u32>,
    /// Whether it opens every workspace's media.
    every: bool,
    access: Arc<dyn BlobAccess>,
    /// One ask at a time per connection: a connection that floods requests waits on its own.
    asking: Arc<tokio::sync::Semaphore>,
}

impl Caller {
    fn new(uid: Option<u32>, access: &Arc<dyn BlobAccess>) -> Self {
        Self {
            every: uid.is_none_or(|uid| access.every_workspace(uid)),
            uid,
            access: Arc::clone(access),
            asking: Arc::new(tokio::sync::Semaphore::new(1)),
        }
    }

    /// Whether this account may open `workspace`'s media, asked now: why not when it may not.
    async fn may_open(&self, workspace: &str) -> Result<(), String> {
        let Some(uid) = self.uid.filter(|_| !self.every) else {
            return Ok(());
        };
        let holds = match self.asking.acquire().await {
            Ok(_asking) => {
                Arc::clone(&self.access)
                    .holds(uid, workspace.to_owned())
                    .await
            }
            Err(error) => Err(error.to_string()),
        };
        match holds {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!(
                "account {uid} holds no workspace {workspace} on this computer, so its media is not open to it"
            )),
            Err(why) => Err(format!(
                "whether account {uid} holds workspace {workspace} could not be asked, so its media is not open to it: {why}"
            )),
        }
    }
}

/// Serve one accepted connection of `caller`'s: read its handoff, then answer frames until the
/// peer goes away. An app's scope in a workspace the account may not open is refused with why,
/// and the connection closed; each request on a scope asks again.
async fn serve_connection(
    mut stream: tilo_socket::tokio::Stream,
    caller: Caller,
    backend: Arc<dyn BlobBackend>,
    runtime: tokio::runtime::Handle,
) -> io::Result<()> {
    let actor = tokio::time::timeout(HANDOFF_TIMEOUT, read_handoff(&mut stream))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "handoff timed out"))??;
    let root: Arc<dyn ServeObject> = match actor {
        BlobActor::App(scope) => {
            if let Err(why) = caller.may_open(scope.workspace()).await {
                // A peer that never asks is not waited for.
                return tokio::time::timeout(HANDOFF_TIMEOUT, refuse_connected(stream, why))
                    .await
                    .unwrap_or(Ok(()));
            }
            Arc::new(ScopedBlobs {
                scope,
                caller,
                backend,
                runtime,
            })
        }
        BlobActor::Session => Arc::new(SessionServer {
            caller,
            backend,
            runtime,
        }),
    };
    serve_connected(stream, root).await
}

async fn on_runtime<T: Send + 'static>(
    runtime: &tokio::runtime::Handle,
    future: BlobFuture<T>,
) -> Result<T, String> {
    runtime
        .spawn(future)
        .await
        .map_err(|error| format!("document media backend failed: {error}"))
}

fn checked_hash(hash: String) -> Result<String, String> {
    if valid_hash(&hash) {
        Ok(hash)
    } else {
        Err(BlobError::InvalidHash.to_string())
    }
}

struct ScopedBlobs {
    scope: BlobScope,
    /// Whose connection it is: asked again at each request, so an account that left the
    /// workspace reads and writes nothing more of it through a scope it opened before. An upload
    /// or a read already answered finishes.
    caller: Caller,
    backend: Arc<dyn BlobBackend>,
    runtime: tokio::runtime::Handle,
}

impl ServeObject for ScopedBlobs {
    fn dispatch(
        self: Arc<Self>,
        capabilities: &Capabilities,
        request: FsRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FsReply, String>> + Send + 'static>> {
        let capabilities = capabilities.clone();
        Box::pin(async move {
            self.caller.may_open(self.scope.workspace()).await?;
            let scope = &self.scope;
            match request {
                FsRequest::Put { bytes, mime } => {
                    if bytes.len() > MAX_PUT_CHUNK {
                        return Err(BlobError::TooLarge {
                            len: bytes.len() as u64,
                            limit: MAX_PUT_CHUNK as u64,
                        }
                        .to_string());
                    }
                    let stored = on_runtime(
                        &self.runtime,
                        Arc::clone(&self.backend).put(scope.clone(), bytes, mime),
                    )
                    .await?
                    .map_err(|error| error.to_string())?;
                    Ok(FsReply::Blob(stored))
                }
                FsRequest::Upload { mime } => Ok(start_upload(
                    &self.backend,
                    &self.runtime,
                    &capabilities,
                    scope.clone(),
                    mime,
                    UploadKind::Media,
                )),
                FsRequest::UploadSealed { mime } => Ok(start_upload(
                    &self.backend,
                    &self.runtime,
                    &capabilities,
                    scope.clone(),
                    mime,
                    UploadKind::Sealed,
                )),
                FsRequest::UploadFile { mime } => Ok(start_upload(
                    &self.backend,
                    &self.runtime,
                    &capabilities,
                    scope.clone(),
                    mime,
                    UploadKind::File,
                )),
                FsRequest::Get {
                    hash,
                    offset,
                    max_len,
                } => {
                    let hash = checked_hash(hash)?;
                    let max_len = max_len.min(MAX_READ_CHUNK);
                    let outcome = on_runtime(
                        &self.runtime,
                        Arc::clone(&self.backend).read(scope.clone(), hash, offset, max_len),
                    )
                    .await?;
                    Ok(FsReply::BlobRead(outcome))
                }
                FsRequest::Has { hash } => {
                    let hash = checked_hash(hash)?;
                    let present = on_runtime(
                        &self.runtime,
                        Arc::clone(&self.backend).has(scope.clone(), hash),
                    )
                    .await?;
                    Ok(FsReply::Present(present))
                }
                FsRequest::Size { hash } => {
                    let hash = checked_hash(hash)?;
                    let size = on_runtime(
                        &self.runtime,
                        Arc::clone(&self.backend).size(scope.clone(), hash),
                    )
                    .await?;
                    Ok(FsReply::Size(size))
                }
                FsRequest::PublicContent { name } => {
                    let copy = Arc::new(PublicContentServer {
                        scope: scope.clone(),
                        name,
                        backend: Arc::clone(&self.backend),
                        runtime: self.runtime.clone(),
                    });
                    Ok(FsReply::Handle(Some(capabilities.register(copy))))
                }
                _ => Err("unexpected document media request".into()),
            }
        })
    }
}

struct PublicContentServer {
    scope: BlobScope,
    name: String,
    backend: Arc<dyn BlobBackend>,
    runtime: tokio::runtime::Handle,
}

impl ServeObject for PublicContentServer {
    fn dispatch(
        self: Arc<Self>,
        _: &Capabilities,
        request: FsRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FsReply, String>> + Send + 'static>> {
        Box::pin(async move {
            match request {
                FsRequest::PublicKeep => on_runtime(
                    &self.runtime,
                    Arc::clone(&self.backend).public_keep(self.scope.clone(), self.name.clone()),
                )
                .await?
                .map_err(|error| error.to_string())
                .map(|()| FsReply::Empty),
                FsRequest::PublicRelease => on_runtime(
                    &self.runtime,
                    Arc::clone(&self.backend).public_release(self.scope.clone(), self.name.clone()),
                )
                .await?
                .map_err(|error| error.to_string())
                .map(|()| FsReply::Empty),
                FsRequest::PublicRead { offset, max_len } => {
                    let max_len = max_len.min(MAX_READ_CHUNK);
                    let read = on_runtime(
                        &self.runtime,
                        Arc::clone(&self.backend).public_read(self.name.clone(), offset, max_len),
                    )
                    .await?
                    .map_err(|error| error.to_string())?;
                    Ok(FsReply::PublicRead {
                        read: read.outcome,
                        hash: read.hash.unwrap_or_default(),
                    })
                }
                _ => Err("unexpected public content request".into()),
            }
        })
    }
}

struct Uploading {
    pieces: BlobChunkSender,
    stored: tokio::task::JoinHandle<Result<BlobRef, BlobError>>,
    /// Bytes written so far.
    len: u64,
    writing: tokio::sync::watch::Receiver<bool>,
    /// Whether this upload is a file's content, which the media capability's
    /// size does not bound.
    file: bool,
}

/// Begin an upload of `scope`'s content, media or file: the backend consumes
/// the pieces as they are written, so nothing here holds the whole payload.
/// What an upload keeps.
#[derive(Clone, Copy)]
enum UploadKind {
    /// Document media, under its own address.
    Media,
    /// A file's content, which the media capability's size does not bound.
    File,
    /// A record's part, which the backend seals.
    Sealed,
}

fn start_upload(
    backend: &Arc<dyn BlobBackend>,
    runtime: &tokio::runtime::Handle,
    capabilities: &Capabilities,
    scope: BlobScope,
    mime: String,
    kind: UploadKind,
) -> FsReply {
    let (pieces, chunks) = BlobChunks::channel(UPLOAD_PIECES_IN_FLIGHT);
    let backend = Arc::clone(backend);
    let stored = runtime.spawn(match kind {
        UploadKind::Media => backend.put_stream(scope, chunks, mime),
        UploadKind::File => backend.put_file_stream(scope, chunks, mime),
        UploadKind::Sealed => backend.put_sealed_stream(scope, chunks, mime),
    });
    let file = matches!(kind, UploadKind::File);
    let (ended, writing) = tokio::sync::watch::channel(false);
    let upload = Arc::new(Upload {
        state: tokio::sync::Mutex::new(Some(Uploading {
            pieces,
            stored,
            len: 0,
            writing,
            file,
        })),
        ended,
    });
    FsReply::Handle(Some(capabilities.register(upload)))
}

struct Upload {
    state: tokio::sync::Mutex<Option<Uploading>>,
    ended: tokio::sync::watch::Sender<bool>,
}

impl Upload {
    fn busy(message: &str) -> String {
        message.into()
    }

    fn refuse(&self, message: &str) -> String {
        self.ended.send_replace(true);
        message.into()
    }
}

impl ServeObject for Upload {
    fn dispatch(
        self: Arc<Self>,
        _: &Capabilities,
        request: FsRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FsReply, String>> + Send + 'static>> {
        Box::pin(async move {
            match request {
                FsRequest::UploadWrite { bytes } => {
                    let Ok(mut state) = self.state.try_lock() else {
                        return Err(self.refuse("an upload takes one write at a time"));
                    };
                    let Some(upload) = state.as_mut() else {
                        return Err(Self::busy("upload already finished"));
                    };
                    let len = upload.len.saturating_add(bytes.len() as u64);
                    if bytes.len() > MAX_PUT_CHUNK || (!upload.file && len > MAX_BLOB_BYTES) {
                        *state = None;
                        return Err(BlobError::TooLarge {
                            len,
                            limit: MAX_BLOB_BYTES,
                        }
                        .to_string());
                    }
                    upload.len = len;
                    for piece in bytes.chunks(UPLOAD_PIECE) {
                        if *upload.writing.borrow_and_update() {
                            *state = None;
                            return Err(Self::busy("upload already finished"));
                        }
                        let sent = tokio::select! {
                            biased;
                            _ = upload.writing.changed() => false,
                            sent = upload.pieces.send(piece.to_vec()) => sent.is_ok(),
                        };
                        if !sent {
                            *state = None;
                            return Err(Self::busy("upload already finished"));
                        }
                    }
                    Ok(FsReply::Empty)
                }
                FsRequest::UploadFinish => {
                    let Ok(mut state) = self.state.try_lock() else {
                        return Err(self.refuse("an upload finishes after its last write"));
                    };
                    let Some(upload) = state.take() else {
                        return Err(Self::busy("upload already finished"));
                    };
                    drop(state);
                    // A backend that stopped reading answers why below.
                    let ended = upload.pieces.finish().await;
                    let stored = upload
                        .stored
                        .await
                        .map_err(|error| format!("document media backend failed: {error}"))?
                        .and_then(|stored| ended.map(|()| stored))
                        .map_err(|error| error.to_string())?;
                    Ok(FsReply::Blob(stored))
                }
                _ => Err("unexpected upload request".into()),
            }
        })
    }
}

struct SessionServer {
    /// Whose session it is: what decides which workspaces it opens.
    caller: Caller,
    backend: Arc<dyn BlobBackend>,
    runtime: tokio::runtime::Handle,
}

impl ServeObject for SessionServer {
    fn dispatch(
        self: Arc<Self>,
        capabilities: &Capabilities,
        request: FsRequest,
    ) -> Pin<Box<dyn Future<Output = Result<FsReply, String>> + Send + 'static>> {
        let capabilities = capabilities.clone();
        Box::pin(async move {
            match request {
                FsRequest::SessionScope { workspace, app } => {
                    let scope =
                        BlobScope::new(workspace, app).map_err(|error| error.to_string())?;
                    self.caller.may_open(scope.workspace()).await?;
                    let blobs = Arc::new(ScopedBlobs {
                        scope,
                        caller: self.caller.clone(),
                        backend: Arc::clone(&self.backend),
                        runtime: self.runtime.clone(),
                    });
                    Ok(FsReply::Scope(capabilities.register(blobs)))
                }
                FsRequest::SessionRefreshPublic => {
                    let refreshed =
                        on_runtime(&self.runtime, Arc::clone(&self.backend).refresh_public())
                            .await?;
                    Ok(FsReply::Refreshed(refreshed))
                }
                FsRequest::SessionWant {
                    workspace,
                    app,
                    hash,
                } => {
                    let scope =
                        BlobScope::new(workspace, app).map_err(|error| error.to_string())?;
                    self.caller.may_open(scope.workspace()).await?;
                    let hash = checked_hash(hash)?;
                    // Off this connection's own answer: what fetches the content comes back to
                    // the store this connection is served from, and would wait on itself here.
                    let backend = Arc::clone(&self.backend);
                    self.runtime
                        .spawn_blocking(move || backend.fetching(&scope, &hash));
                    Ok(FsReply::Empty)
                }
                _ => Err("unexpected session media request".into()),
            }
        })
    }
}

#[cfg(test)]
mod tests;
