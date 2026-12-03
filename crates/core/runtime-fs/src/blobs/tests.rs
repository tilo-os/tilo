use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use runtime_portal::NotAvailable;
use tilo_fs_client::blobs::{
    BLOB_HANDOFF_MAGIC, BlobClient, MAX_PUT_CHUNK, MAX_READ_CHUNK, write_handoff,
};
use tilo_fs_client::connection::{Capabilities, Connection, Object, ServeObject};
use tilo_fs_client::wire::FsReply;

use super::*;

type Dispatch = Pin<Box<dyn Future<Output = Result<FsReply, String>> + Send + 'static>>;

/// Scope-checked in-memory backend: the protocol's contract, not the
/// daemon's storage.
#[derive(Default)]
struct MemoryBackend {
    bytes: Mutex<HashMap<String, Vec<u8>>>,
    refs: Mutex<HashSet<(String, String)>>,
    pending: Mutex<HashSet<String>>,
    reads: Mutex<Vec<(u64, u32)>>,
    pieces: Mutex<Vec<usize>>,
    /// Streamed puts that ended without finishing, so stored nothing.
    abandoned: std::sync::atomic::AtomicUsize,
    stall: tokio::sync::Mutex<()>,
}

impl MemoryBackend {
    fn keep(&self, scope: &BlobScope, bytes: Vec<u8>, mime: String) -> BlobRef {
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let len = bytes.len() as u64;
        self.bytes.lock().unwrap().insert(hash.clone(), bytes);
        self.refs
            .lock()
            .unwrap()
            .insert((scope.workspace().to_owned(), hash.clone()));
        BlobRef { hash, len, mime }
    }
}

impl BlobBackend for MemoryBackend {
    fn put(
        self: Arc<Self>,
        scope: BlobScope,
        bytes: Vec<u8>,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>> {
        Box::pin(async move { Ok(self.keep(&scope, bytes, mime)) })
    }

    fn put_stream(
        self: Arc<Self>,
        scope: BlobScope,
        mut chunks: BlobChunks,
        mime: String,
    ) -> BlobFuture<Result<BlobRef, BlobError>> {
        Box::pin(async move {
            drop(self.stall.lock().await);
            let mut bytes = Vec::new();
            while let Some(piece) = chunks.next().await {
                let Ok(piece) = piece else {
                    self.abandoned
                        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return Err(BlobError::Refused("abandoned".into()));
                };
                self.pieces.lock().unwrap().push(piece.len());
                bytes.extend_from_slice(&piece);
            }
            Ok(self.keep(&scope, bytes, mime))
        })
    }

    fn read(
        self: Arc<Self>,
        scope: BlobScope,
        hash: String,
        offset: u64,
        max_len: u32,
    ) -> BlobFuture<ReadOutcome> {
        Box::pin(async move {
            self.reads.lock().unwrap().push((offset, max_len));
            if self.pending.lock().unwrap().contains(&hash) {
                return ReadOutcome::Pending;
            }
            if !self
                .refs
                .lock()
                .unwrap()
                .contains(&(scope.workspace().to_owned(), hash.clone()))
            {
                return ReadOutcome::Unavailable;
            }
            let bytes = self.bytes.lock().unwrap();
            let Some(content) = bytes.get(&hash) else {
                return ReadOutcome::Unavailable;
            };
            let start = usize::try_from(offset).unwrap().min(content.len());
            let end = start.saturating_add(max_len as usize).min(content.len());
            let ready = ReadOutcome::Ready {
                bytes: content[start..end].to_vec(),
                total_len: content.len() as u64,
            };
            drop(bytes);
            ready
        })
    }

    fn has(self: Arc<Self>, scope: BlobScope, hash: String) -> BlobFuture<bool> {
        Box::pin(async move {
            self.refs
                .lock()
                .unwrap()
                .contains(&(scope.workspace().to_owned(), hash))
        })
    }

    fn size(self: Arc<Self>, scope: BlobScope, hash: String) -> BlobFuture<Option<u64>> {
        Box::pin(async move {
            if !self
                .refs
                .lock()
                .unwrap()
                .contains(&(scope.workspace().to_owned(), hash.clone()))
            {
                return None;
            }
            self.bytes
                .lock()
                .unwrap()
                .get(&hash)
                .map(|bytes| bytes.len() as u64)
        })
    }
}

#[test]
fn mit_app_blob_client_cannot_mint_another_scope() {
    let harness = Harness::start();
    let app: tilo_fs_client::blobs::BlobClient = harness.app("workspace-1", "so.tilo.photos");
    assert_eq!(
        app.scope("workspace-2", "so.tilo.photos").unwrap_err(),
        BlobError::InvalidScope
    );
    assert_eq!(app.refresh_public(), Err(BlobError::InvalidScope));
    let stored = app.put(b"scoped bytes", "").unwrap();
    assert_eq!(
        app.read_all(&stored.hash).unwrap(),
        ReadOutcome::Ready {
            bytes: b"scoped bytes".to_vec(),
            total_len: 12,
        }
    );
}

struct Harness {
    socket: std::path::PathBuf,
    backend: Arc<MemoryBackend>,
    _dir: tempfile::TempDir,
    _runtime: tokio::runtime::Runtime,
}

impl Harness {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("blobs.sock");
        let listener = tilo_socket::bind(&socket).unwrap();
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let backend = Arc::new(MemoryBackend::default());
        spawn_blob_server(
            listener,
            Arc::clone(&backend) as Arc<dyn BlobBackend>,
            Arc::new(DeviceAccounts::at(None)),
            runtime.handle().clone(),
        )
        .unwrap();
        Self {
            socket,
            backend,
            _dir: dir,
            _runtime: runtime,
        }
    }

    fn app(&self, workspace: &str, app: &str) -> BlobClient {
        let mut stream = tilo_socket::connect(&self.socket).unwrap();
        write_handoff(
            &mut stream,
            &BlobActor::App(BlobScope::new(workspace, app).unwrap()),
        )
        .unwrap();
        BlobClient::from_app_stream(stream).unwrap()
    }
}

tilo_test_env::scenario! {
    fn blob_reads_are_confined_to_one_actor_and_scope;

    phase a_second_connection_of_the_same_scope_reads_what_the_first_put;
    {
        let harness = Harness::start();
        let writer = harness.app("workspace-1", "so.tilo.photos");
        let stored = writer.put(b"portable image bytes", "image/png").unwrap();
        assert_eq!(stored.len, 20);
        assert_eq!(stored.mime, "image/png");

        let reader = harness.app("workspace-1", "so.tilo.photos");
        assert!(reader.has(&stored.hash).unwrap());
        assert_eq!(reader.size(&stored.hash).unwrap(), Some(20));
        assert_eq!(
            reader.read_all(&stored.hash).unwrap(),
            ReadOutcome::Ready {
                bytes: b"portable image bytes".to_vec(),
                total_len: 20,
            }
        );
        assert_eq!(
            reader.read(&stored.hash, 9, 5).unwrap(),
            ReadOutcome::Ready {
                bytes: b"image".to_vec(),
                total_len: 20,
            }
        );
    }

    phase another_workspace_holding_the_hash_reads_nothing;
    {
        let harness = Harness::start();
        let stored = harness
            .app("workspace-1", "so.tilo.photos")
            .put(b"private", "")
            .unwrap();
        let neighbour = harness.app("workspace-1", "so.tilo.chat");
        assert!(neighbour.has(&stored.hash).unwrap());
        let stranger = harness.app("workspace-2", "so.tilo.photos");
        assert_eq!(
            stranger.read_all(&stored.hash).unwrap(),
            ReadOutcome::Unavailable
        );
        assert!(!stranger.has(&stored.hash).unwrap());
        assert_eq!(stranger.size(&stored.hash).unwrap(), None);
    }

    phase the_session_reads_only_through_an_app_scope;
    {
        let harness = Harness::start();
        let stored = harness
            .app("workspace-1", "so.tilo.photos")
            .put(b"launch me", "")
            .unwrap();
        let session = BlobClient::connect_session(&harness.socket).unwrap();
        assert_eq!(session.has(&stored.hash), Err(BlobError::InvalidScope));
        let photos = session.scope("workspace-1", "so.tilo.photos").unwrap();
        assert!(matches!(
            photos.read_all(&stored.hash).unwrap(),
            ReadOutcome::Ready { .. }
        ));
        let elsewhere = session.scope("workspace-2", "so.tilo.photos").unwrap();
        assert_eq!(
            elsewhere.read_all(&stored.hash).unwrap(),
            ReadOutcome::Unavailable
        );
        assert_eq!(
            photos.scope("workspace-1", "x").unwrap_err(),
            BlobError::InvalidScope
        );
        assert_eq!(
            session.scope("../workspace", "so.tilo.chat").unwrap_err(),
            BlobError::InvalidScope
        );
    }

    phase handoff_frames_fix_exactly_one_valid_actor;
    {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let decode = |actor: &BlobActor| {
            let mut frame = Vec::new();
            write_handoff(&mut frame, actor).unwrap();
            runtime.block_on(read_handoff(&mut frame.as_slice()))
        };
        let app = BlobActor::App(BlobScope::new("workspace-1", "so.tilo.notes").unwrap());
        assert_eq!(decode(&app).unwrap(), app);
        assert_eq!(
            decode(&BlobActor::Session).unwrap(),
            BlobActor::Session
        );

        let raw = |json: &str| {
            let mut frame = BLOB_HANDOFF_MAGIC.to_vec();
            frame.extend_from_slice(&u32::try_from(json.len()).unwrap().to_le_bytes());
            frame.extend_from_slice(json.as_bytes());
            runtime.block_on(read_handoff(&mut frame.as_slice()))
        };
        assert_eq!(
            raw(r#"{"protocol":1,"actor":"app","workspace":"workspace-1","app_id":"so.tilo.notes"}"#)
                .unwrap(),
            app
        );
        for bad in [
            r#"{"protocol":2,"actor":"session"}"#,
            r#"{"protocol":1,"actor":"session","workspace":"r"}"#,
            r#"{"protocol":1,"actor":"app","workspace":"..","app_id":"a"}"#,
            r#"{"protocol":1,"actor":"app","workspace":"a/b","app_id":"a"}"#,
            r#"{"protocol":1,"actor":"root"}"#,
            r#"{"protocol":1,"actor":"session","extra":true}"#,
        ] {
            assert!(raw(bad).is_err(), "{bad} must be refused");
        }
        let mut wrong_magic = b"QCL1".to_vec();
        wrong_magic.extend_from_slice(&0_u32.to_le_bytes());
        assert!(
            runtime
                .block_on(read_handoff(&mut wrong_magic.as_slice()))
                .is_err()
        );
    }
}

tilo_test_env::scenario! {
    fn blob_content_streams_verifies_and_refuses_bad_input_early;

    phase content_larger_than_one_message_streams_and_verifies;
    {
        let harness = Harness::start();
        let client = harness.app("workspace-1", "so.tilo.photos");
        let big: Vec<u8> = (0..(MAX_PUT_CHUNK * 2 + 17))
            .map(|index| u8::try_from(index % 251).unwrap())
            .collect();
        let stored = client.put(&big, "application/octet-stream").unwrap();
        assert_eq!(stored.len, big.len() as u64);
        assert_eq!(
            client.read_all(&stored.hash).unwrap(),
            ReadOutcome::Ready {
                total_len: big.len() as u64,
                bytes: big,
            }
        );
    }

    phase pending_content_is_reported_not_waited_for;
    {
        let harness = Harness::start();
        let client = harness.app("workspace-1", "so.tilo.photos");
        let hash = blake3::hash(b"on its way").to_hex().to_string();
        harness.backend.pending.lock().unwrap().insert(hash.clone());
        assert_eq!(client.read_all(&hash).unwrap(), ReadOutcome::Pending);
    }

    phase malformed_hashes_and_oversized_puts_are_refused_before_the_wire;
    {
        let harness = Harness::start();
        let client = harness.app("workspace-1", "so.tilo.photos");
        assert_eq!(client.has("../../etc/passwd"), Err(BlobError::InvalidHash));
        assert_eq!(
            client.read(&"A".repeat(64), 0, 1),
            Err(BlobError::InvalidHash)
        );
        let too_big = vec![0_u8; usize::try_from(MAX_BLOB_BYTES).unwrap() + 1];
        assert!(matches!(
            client.put(&too_big, ""),
            Err(BlobError::TooLarge { .. })
        ));
    }
}

#[test]
fn blob_reader_fetches_ranges_as_it_is_read() {
    let harness = Harness::start();
    let client = harness.app("workspace-1", "so.tilo.photos");
    let len = MAX_READ_CHUNK as usize * 2 + 3;
    let big: Vec<u8> = (0..len).map(pattern).collect();
    let stored = client.put(&big, "").unwrap();
    harness.backend.reads.lock().unwrap().clear();

    // phase: only_the_first_range_is_read_before_the_reader_is_consumed
    let mut reader = client.open_reader(&stored.hash).unwrap().unwrap();
    assert_eq!(reader.len(), len as u64);
    assert_eq!(
        *harness.backend.reads.lock().unwrap(),
        [(0, MAX_READ_CHUNK)]
    );
    let mut first = vec![0_u8; MAX_READ_CHUNK as usize];
    io::Read::read_exact(&mut reader, &mut first).unwrap();
    assert_eq!(harness.backend.reads.lock().unwrap().len(), 1);
    let mut rest = Vec::new();
    io::Read::read_to_end(&mut reader, &mut rest).unwrap();
    first.extend_from_slice(&rest);
    assert_eq!(first, big);
    assert_eq!(
        *harness.backend.reads.lock().unwrap(),
        [
            (0, MAX_READ_CHUNK),
            (u64::from(MAX_READ_CHUNK), MAX_READ_CHUNK),
            (u64::from(MAX_READ_CHUNK) * 2, MAX_READ_CHUNK),
        ]
    );

    // phase: pending_and_unavailable_content_opens_no_reader
    let pending = blake3::hash(b"on its way").to_hex().to_string();
    harness
        .backend
        .pending
        .lock()
        .unwrap()
        .insert(pending.clone());
    assert!(client.open_reader(&pending).unwrap().is_none());
    let absent = blake3::hash(b"never put").to_hex().to_string();
    assert!(client.open_reader(&absent).unwrap().is_none());

    // phase: read_all_verifies_and_refuses_other_bytes
    let small = client.put(b"twelve bytes", "").unwrap();
    harness
        .backend
        .bytes
        .lock()
        .unwrap()
        .insert(small.hash.clone(), b"twelve bytez".to_vec());
    assert_eq!(
        client.read_all(&small.hash),
        Err(BlobError::Refused("content does not match its hash".into()))
    );
}

type Shared<T> = Arc<Mutex<T>>;

struct Recording {
    content: Shared<HashMap<String, Vec<u8>>>,
    writes: Shared<Vec<usize>>,
}

impl Recording {
    fn keep(&self, bytes: Vec<u8>, mime: String) -> BlobRef {
        let hash = blake3::hash(&bytes).to_hex().to_string();
        let len = bytes.len() as u64;
        self.content.lock().unwrap().insert(hash.clone(), bytes);
        BlobRef { hash, len, mime }
    }
}

fn ready(reply: Result<FsReply, String>) -> Dispatch {
    Box::pin(std::future::ready(reply))
}

impl ServeObject for Recording {
    fn dispatch(self: Arc<Self>, capabilities: &Capabilities, request: FsRequest) -> Dispatch {
        match request {
            FsRequest::Put { bytes, mime } => ready(Ok(FsReply::Blob(self.keep(bytes, mime)))),
            FsRequest::Upload { mime } => {
                let upload = RecordingUpload {
                    store: Arc::clone(&self),
                    mime,
                    buffer: Mutex::new(Vec::new()),
                };
                ready(Ok(FsReply::Handle(Some(
                    capabilities.register(Arc::new(upload)),
                ))))
            }
            FsRequest::Get {
                hash,
                offset,
                max_len,
            } => ready(Ok(FsReply::BlobRead(self.read(&hash, offset, max_len)))),
            _ => ready(Err("unexpected document media request".into())),
        }
    }
}

impl Recording {
    fn read(&self, hash: &str, offset: u64, max_len: u32) -> ReadOutcome {
        let Some(bytes) = self.content.lock().unwrap().get(hash).cloned() else {
            return ReadOutcome::Unavailable;
        };
        let start = usize::try_from(offset).unwrap().min(bytes.len());
        let end = start.saturating_add(max_len as usize).min(bytes.len());
        ReadOutcome::Ready {
            bytes: bytes[start..end].to_vec(),
            total_len: bytes.len() as u64,
        }
    }
}

struct RecordingUpload {
    store: Arc<Recording>,
    mime: String,
    buffer: Mutex<Vec<u8>>,
}

impl ServeObject for RecordingUpload {
    fn dispatch(self: Arc<Self>, _: &Capabilities, request: FsRequest) -> Dispatch {
        match request {
            FsRequest::UploadWrite { bytes } => {
                self.store.writes.lock().unwrap().push(bytes.len());
                self.buffer.lock().unwrap().extend_from_slice(&bytes);
                ready(Ok(FsReply::Empty))
            }
            FsRequest::UploadFinish => {
                let bytes = std::mem::take(&mut *self.buffer.lock().unwrap());
                ready(Ok(FsReply::Blob(self.store.keep(bytes, self.mime.clone()))))
            }
            _ => ready(Err("unexpected upload request".into())),
        }
    }
}

/// An app connection to a [`Recording`] served on its own thread.
struct Recorded {
    client: BlobClient,
    /// The length of every upload write, in arrival order.
    writes: Shared<Vec<usize>>,
    content: Shared<HashMap<String, Vec<u8>>>,
}

fn recording_client() -> Recorded {
    let writes = Arc::new(Mutex::new(Vec::new()));
    let content = Arc::new(Mutex::new(HashMap::new()));
    let recording = Arc::new(Recording {
        content: Arc::clone(&content),
        writes: Arc::clone(&writes),
    });
    let (app_end, server_end) = tilo_socket::pair().unwrap();
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let server_end = tilo_socket::tokio::from_std(server_end).unwrap();
            let _ = serve_connected(server_end, recording).await;
        });
    });
    Recorded {
        client: BlobClient::from_app_stream(app_end).unwrap(),
        writes,
        content,
    }
}

fn pattern(index: usize) -> u8 {
    u8::try_from(index % 251).unwrap()
}

/// Yields `len` bytes of [`pattern`] and records how far it ran ahead of
/// what the store had received: the bytes a put was holding.
struct Watched {
    len: usize,
    at: usize,
    received: Shared<Vec<usize>>,
    most_held: usize,
    fail_at: Option<usize>,
}

impl Watched {
    fn new(len: usize, received: &Shared<Vec<usize>>) -> Self {
        Self {
            len,
            at: 0,
            received: Arc::clone(received),
            most_held: 0,
            fail_at: None,
        }
    }
}

impl io::Read for Watched {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.fail_at.is_some_and(|at| self.at >= at) {
            return Err(io::Error::other("the source went away"));
        }
        let n = buf.len().min(self.len.saturating_sub(self.at));
        for (offset, byte) in buf[..n].iter_mut().enumerate() {
            *byte = pattern(self.at.saturating_add(offset));
        }
        self.at = self.at.saturating_add(n);
        let received: usize = self.received.lock().unwrap().iter().sum();
        self.most_held = self.most_held.max(self.at.saturating_sub(received));
        Ok(n)
    }
}

tilo_test_env::scenario! {
    fn put_reader_streams_one_chunk_at_a_time_and_checks_the_reference;

    phase content_larger_than_a_piece_reaches_the_store_piece_by_piece;
    {
        let Recorded { client, writes, .. } = recording_client();
        let len = UPLOAD_PIECE * 3 + 5;
        let mut reader = Watched::new(len, &writes);
        let stored = client
            .put_reader(&mut reader, "application/octet-stream")
            .unwrap();
        let content: Vec<u8> = (0..len).map(pattern).collect();
        assert_eq!(stored.hash, blake3::hash(&content).to_hex().as_str());
        assert_eq!(stored.len, len as u64);
        assert_eq!(
            *writes.lock().unwrap(),
            [UPLOAD_PIECE, UPLOAD_PIECE, UPLOAD_PIECE, 5],
            "the store saw one write per piece"
        );
        assert!(
            reader.most_held <= UPLOAD_PIECE,
            "a put held {} bytes the store had not received",
            reader.most_held
        );
        assert_eq!(
            client.read_all(&stored.hash).unwrap(),
            ReadOutcome::Ready {
                bytes: content,
                total_len: len as u64,
            }
        );
    }

    phase content_shorter_than_a_piece_is_one_put;
    {
        let Recorded {
            client,
            writes,
            content: store,
        } = recording_client();
        let stored = client
            .put_reader(&mut Watched::new(UPLOAD_PIECE - 1, &writes), "")
            .unwrap();
        assert!(writes.lock().unwrap().is_empty());
        assert!(store.lock().unwrap().contains_key(&stored.hash));
        let empty = client.put_reader(&mut io::empty(), "").unwrap();
        assert_eq!(empty.hash, blake3::hash(b"").to_hex().as_str());
        let exact = client
            .put_reader(&mut Watched::new(UPLOAD_PIECE, &writes), "")
            .unwrap();
        assert_eq!(*writes.lock().unwrap(), [UPLOAD_PIECE]);
        assert_eq!(exact.len, UPLOAD_PIECE as u64);
    }

    phase oversized_content_is_refused_one_byte_past_the_limit;
    {
        let Recorded {
            client,
            writes,
            content: store,
        } = recording_client();
        let limit = usize::try_from(MAX_BLOB_BYTES).unwrap();
        let mut reader = Watched::new(limit + MAX_PUT_CHUNK * 2, &writes);
        assert!(matches!(
            client.put_reader(&mut reader, ""),
            Err(BlobError::TooLarge { .. })
        ));
        assert_eq!(
            reader.at,
            limit + 1,
            "read one byte past the limit, no more"
        );
        assert!(reader.most_held <= MAX_PUT_CHUNK);
        assert!(store.lock().unwrap().is_empty(), "nothing was stored");
    }

    phase a_failing_source_stores_nothing;
    {
        let Recorded {
            client,
            writes,
            content: store,
        } = recording_client();
        let mut reader = Watched::new(MAX_PUT_CHUNK * 3, &writes);
        reader.fail_at = Some(MAX_PUT_CHUNK + 7);
        assert!(matches!(
            client.put_reader(&mut reader, ""),
            Err(BlobError::Input(_))
        ));
        assert!(store.lock().unwrap().is_empty());
        assert!(client.put(b"after", "").is_ok());
    }
}

/// Runs `scenario` against the `workspace-1` photos scope of `harness` as a raw
/// framed peer, which `BlobClient`'s own checks do not constrain.
fn raw_app<F, Fut>(harness: &Harness, scenario: F)
where
    F: FnOnce(Arc<Object>) -> Fut,
    Fut: Future<Output = ()>,
{
    let mut stream = tilo_socket::connect(&harness.socket).unwrap();
    write_handoff(
        &mut stream,
        &BlobActor::App(BlobScope::new("workspace-1", "so.tilo.photos").unwrap()),
    )
    .unwrap();
    let connection = Connection::connect("test-raw-media", stream).unwrap();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    runtime.block_on(scenario(Object::root(connection)));
}

async fn open_upload(blobs: &Arc<Object>) -> Arc<Object> {
    let answered = blobs
        .call(FsRequest::Upload {
            mime: String::new(),
        })
        .await;
    let Ok(FsReply::Handle(Some(upload))) = answered else {
        panic!("the server did not hand back an upload: {answered:?}");
    };
    blobs.capability(upload)
}

async fn write_upload(upload: &Arc<Object>, bytes: &[u8]) -> Result<FsReply, NotAvailable> {
    upload
        .call(FsRequest::UploadWrite {
            bytes: bytes.to_vec(),
        })
        .await
}

/// Waits until the backend has seen `count` uploads end without finishing.
fn await_abandoned(backend: &MemoryBackend, count: usize) {
    let deadline = tilo_test_env::hang_deadline();
    while backend.abandoned.load(std::sync::atomic::Ordering::SeqCst) < count {
        assert!(
            std::time::Instant::now() < deadline,
            "the backend never saw the upload end"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

tilo_test_env::scenario! {
    fn the_upload_server_streams_pieces_and_stores_nothing_unfinished;

    phase an_upload_reaches_the_backend_in_bounded_pieces;
    {
        let harness = Harness::start();
        let client = harness.app("workspace-1", "so.tilo.photos");
        let len = MAX_PUT_CHUNK * 2 + 17;
        let content: Vec<u8> = (0..len).map(pattern).collect();
        let stored = client.put(&content, "").unwrap();
        let pieces = harness.backend.pieces.lock().unwrap().clone();
        assert_eq!(pieces.iter().sum::<usize>(), len);
        assert!(
            pieces.iter().all(|piece| *piece <= UPLOAD_PIECE),
            "the backend received pieces larger than {UPLOAD_PIECE} B: {pieces:?}"
        );
        assert_eq!(
            client.read_all(&stored.hash).unwrap(),
            ReadOutcome::Ready {
                bytes: content,
                total_len: len as u64,
            }
        );
    }

    phase an_upload_dropped_before_finishing_stores_nothing;
    {
        let harness = Harness::start();
        raw_app(&harness, |blobs| async move {
            let upload = open_upload(&blobs).await;
            assert!(matches!(
                write_upload(&upload, &[7; 1000]).await,
                Ok(FsReply::Empty)
            ));
            drop(upload);
        });
        await_abandoned(&harness.backend, 1);
        assert!(harness.backend.bytes.lock().unwrap().is_empty());
    }

    phase the_server_refuses_more_than_the_limit_while_streaming;
    {
        let harness = Harness::start();
        raw_app(&harness, |blobs| async move {
            let upload = open_upload(&blobs).await;
            let chunk = vec![1_u8; MAX_PUT_CHUNK];
            for _ in 0..MAX_BLOB_BYTES / MAX_PUT_CHUNK as u64 {
                write_upload(&upload, &chunk).await.unwrap();
            }
            assert!(write_upload(&upload, &[1]).await.is_err());
            assert!(upload.call(FsRequest::UploadFinish).await.is_err());
        });
        await_abandoned(&harness.backend, 1);
        assert!(harness.backend.bytes.lock().unwrap().is_empty());
    }

    phase a_write_pipelined_behind_another_is_refused;
    {
        let harness = Harness::start();
        let stall = harness.backend.stall.blocking_lock();
        raw_app(&harness, |blobs| async move {
            let upload = open_upload(&blobs).await;
            // The backend reads nothing yet, so whichever write is taken
            // cannot be taken in full before the other arrives.
            let bytes = vec![2_u8; MAX_PUT_CHUNK];
            let first = write_upload(&upload, &bytes);
            let second = write_upload(&upload, &bytes);
            let (first, second) = tokio::join!(first, second);
            assert!(
                second.is_err(),
                "a write pipelined behind another is refused"
            );
            assert!(first.is_err(), "a refused pipeline ends its upload");
            drop(stall);
            assert!(upload.call(FsRequest::UploadFinish).await.is_err());
        });
        await_abandoned(&harness.backend, 1);
        assert!(harness.backend.bytes.lock().unwrap().is_empty());
    }
}

/// Ada's account, which holds `workspace-ada`: none a test runs as.
const ADA: u32 = u32::MAX - 3;
/// Bo's account, which holds `workspace-bo` and none of Ada's.
const BO: u32 = u32::MAX - 2;

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn as_ada(_: &tilo_socket::tokio::Stream) -> io::Result<Option<u32>> {
    Ok(Some(ADA))
}

#[expect(
    clippy::unnecessary_wraps,
    reason = "it stands in for the kernel's answer, which can fail"
)]
fn as_bo(_: &tilo_socket::tokio::Stream) -> io::Result<Option<u32>> {
    Ok(Some(BO))
}

/// A stand-in for the computer's daemon at its native endpoint, answering `seats#holds` from the
/// accounts' holdings it is given, and counting the asks.
struct Daemon {
    native: std::path::PathBuf,
    held: Arc<Mutex<HashSet<(u32, String)>>>,
    asked: Arc<std::sync::atomic::AtomicUsize>,
}

impl Daemon {
    fn start(dir: &std::path::Path, held: &[(u32, &str)]) -> Self {
        use std::io::{BufRead as _, Write as _};
        let native = dir.join("native.sock");
        let listener = std::os::unix::net::UnixListener::bind(&native).unwrap();
        let held = Arc::new(Mutex::new(
            held.iter()
                .map(|(uid, workspace)| (*uid, (*workspace).to_owned()))
                .collect::<HashSet<_>>(),
        ));
        let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let (answering, counting) = (Arc::clone(&held), Arc::clone(&asked));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut line = String::new();
                if io::BufReader::new(&stream).read_line(&mut line).is_err() {
                    continue;
                }
                let (uid, workspace) = asked_holds(&line);
                counting.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let holds = answering.lock().unwrap().contains(&(uid, workspace));
                let _ = writeln!(stream, "{{\"holds\":{holds}}}");
            }
        });
        Self {
            native,
            held,
            asked,
        }
    }

    fn asked(&self) -> usize {
        self.asked.load(std::sync::atomic::Ordering::SeqCst)
    }
}

/// The account and workspace a `seats#holds` line asks about.
fn asked_holds(line: &str) -> (u32, String) {
    let field = |name: &str| {
        line.split_once(&format!("\"{name}\":"))
            .unwrap_or_else(|| panic!("{line}"))
            .1
            .split([',', '}'])
            .next()
            .unwrap()
            .trim_matches('"')
            .to_owned()
    };
    assert_eq!(
        field("native"),
        tilo_fs_client::blobs::holds::HOLDS,
        "{line}"
    );
    (field("uid").parse().unwrap(), field("workspace"))
}

/// One store served to two accounts, each on a socket of its own whose every connection the
/// server reads as that account's, deciding what each opens by the production rule asking
/// `daemon`'s endpoint.
struct Accounts {
    ada: std::path::PathBuf,
    bo: std::path::PathBuf,
    _runtime: tokio::runtime::Runtime,
}

impl Accounts {
    fn serve(dir: &std::path::Path, daemon: &std::path::Path) -> Self {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .unwrap();
        let backend: Arc<dyn BlobBackend> = Arc::new(MemoryBackend::default());
        let access: Arc<dyn BlobAccess> = Arc::new(DeviceAccounts::at(Some(daemon.to_path_buf())));
        let mut sockets = Vec::new();
        for (name, peer_of) in [("ada.sock", as_ada as PeerOf), ("bo.sock", as_bo)] {
            let socket = dir.join(name);
            spawn_blob_server_seen_by(
                tilo_socket::bind(&socket).unwrap(),
                Arc::clone(&backend),
                (Arc::clone(&access), peer_of),
                runtime.handle().clone(),
            )
            .unwrap();
            sockets.push(socket);
        }
        let bo = sockets.pop().unwrap();
        let ada = sockets.pop().unwrap();
        Self {
            ada,
            bo,
            _runtime: runtime,
        }
    }
}

fn app_at(socket: &std::path::Path, workspace: &str, app: &str) -> BlobClient {
    let mut stream = tilo_socket::connect(socket).unwrap();
    write_handoff(
        &mut stream,
        &BlobActor::App(BlobScope::new(workspace, app).unwrap()),
    )
    .unwrap();
    BlobClient::from_app_stream(stream).unwrap()
}

/// The session root of a raw framed peer at `socket`, which asks what `BlobClient` would not.
fn raw_session(socket: &std::path::Path) -> Arc<Object> {
    let mut stream = tilo_socket::connect(socket).unwrap();
    write_handoff(&mut stream, &BlobActor::Session).unwrap();
    Object::root(Connection::connect("test-raw-session", stream).unwrap())
}

fn want(workspace: &str, hash: &str) -> FsRequest {
    FsRequest::SessionWant {
        workspace: workspace.to_owned(),
        app: "so.tilo.photos".to_owned(),
        hash: hash.to_owned(),
    }
}

fn refused(error: &impl std::fmt::Display, why: &str) {
    let said = error.to_string();
    assert!(said.contains(why), "refused for another reason: {said}");
}

const HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";

tilo_test_env::scenario! {
    fn an_account_opens_only_the_workspaces_the_daemon_says_it_holds;

    phase the_holding_account_puts_a_picture_and_its_session_reads_it;
    {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), &[(ADA, "workspace-ada"), (BO, "workspace-bo")]);
        let accounts = Accounts::serve(dir.path(), &daemon.native);
        let stored = app_at(&accounts.ada, "workspace-ada", "so.tilo.photos")
            .put(b"a picture", "image/png")
            .unwrap();
        let session = BlobClient::connect_session(&accounts.ada).unwrap();
        assert_eq!(
            session
                .scope("workspace-ada", "so.tilo.photos")
                .unwrap()
                .read_all(&stored.hash)
                .unwrap(),
            ReadOutcome::Ready {
                bytes: b"a picture".to_vec(),
                total_len: 9,
            }
        );
        // The app's handoff, its put, the session's scope and its read: each asked.
        assert_eq!(daemon.asked(), 4);
    }

    phase another_account_claiming_an_app_in_a_workspace_it_does_not_hold_is_refused;
    {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), &[(ADA, "workspace-ada"), (BO, "workspace-bo")]);
        let accounts = Accounts::serve(dir.path(), &daemon.native);
        let stored = app_at(&accounts.ada, "workspace-ada", "so.tilo.photos")
            .put(b"Ada's picture", "image/png")
            .unwrap();
        let claimed = app_at(&accounts.bo, "workspace-ada", "so.tilo.photos");
        refused(
            &claimed.read_all(&stored.hash).unwrap_err(),
            "account 4294967293 holds no workspace workspace-ada on this computer",
        );
        // The refusal closed the connection: nothing more is answered on it.
        assert!(matches!(
            claimed.has(&stored.hash),
            Err(BlobError::Disconnected(_))
        ));
        // Bo's own workspace is open to Bo.
        assert!(app_at(&accounts.bo, "workspace-bo", "so.tilo.photos").put(b"Bo's", "").is_ok());
    }

    phase another_accounts_session_reaches_no_workspace_it_does_not_hold;
    {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), &[(ADA, "workspace-ada"), (BO, "workspace-bo")]);
        let accounts = Accounts::serve(dir.path(), &daemon.native);
        let session = BlobClient::connect_session(&accounts.bo).unwrap();
        refused(
            &session.scope("workspace-ada", "so.tilo.photos").unwrap_err(),
            "account 4294967293 holds no workspace workspace-ada",
        );
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let root = raw_session(&accounts.bo);
            refused(
                &root.call(want("workspace-ada", HASH)).await.unwrap_err(),
                "account 4294967293 holds no workspace workspace-ada",
            );
            // The session goes on serving what Bo holds.
            assert!(matches!(
                root.call(want("workspace-bo", HASH)).await,
                Ok(FsReply::Empty)
            ));
        });
        assert!(session.scope("workspace-bo", "so.tilo.photos").is_ok());
    }

    phase with_no_daemon_answering_nothing_is_opened;
    {
        let dir = tempfile::tempdir().unwrap();
        let accounts = Accounts::serve(dir.path(), &dir.path().join("nobody.sock"));
        refused(
            &app_at(&accounts.ada, "workspace-ada", "so.tilo.photos")
                .put(b"bytes", "")
                .unwrap_err(),
            "whether account 4294967292 holds workspace workspace-ada could not be asked",
        );
        refused(
            &BlobClient::connect_session(&accounts.ada)
                .unwrap()
                .scope("workspace-ada", "so.tilo.photos")
                .unwrap_err(),
            "could not be asked",
        );
    }

    phase after_an_account_leaves_a_workspace_its_next_want_is_refused;
    {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), &[(ADA, "workspace-ada")]);
        let accounts = Accounts::serve(dir.path(), &daemon.native);
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let app = app_at(&accounts.ada, "workspace-ada", "so.tilo.photos");
        let stored = app.put(b"before leaving", "").unwrap();
        let scoped = BlobClient::connect_session(&accounts.ada)
            .unwrap()
            .scope("workspace-ada", "so.tilo.photos")
            .unwrap();
        assert!(scoped.has(&stored.hash).unwrap());
        runtime.block_on(async {
            let root = raw_session(&accounts.ada);
            assert!(matches!(
                root.call(want("workspace-ada", HASH)).await,
                Ok(FsReply::Empty)
            ));
            daemon.held.lock().unwrap().clear();
            refused(
                &root.call(want("workspace-ada", HASH)).await.unwrap_err(),
                "account 4294967292 holds no workspace workspace-ada",
            );
        });
        // What it opened before reads and writes nothing more of the workspace.
        refused(
            &app.read_all(&stored.hash).unwrap_err(),
            "account 4294967292 holds no workspace workspace-ada",
        );
        refused(&app.put(b"after leaving", "").unwrap_err(), "holds no workspace");
        refused(&scoped.has(&stored.hash).unwrap_err(), "holds no workspace");
    }

    phase what_asking_adds_to_a_want;
    {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), &[(ADA, "workspace-ada")]);
        let accounts = Accounts::serve(dir.path(), &daemon.native);
        let own = Harness::start();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            const WANTS: u32 = 200;
            let timed = |socket: std::path::PathBuf, workspace: &'static str| async move {
                let root = raw_session(&socket);
                // The first call opens the connection's driver.
                root.call(want(workspace, HASH)).await.unwrap();
                let started = std::time::Instant::now();
                for _ in 0..WANTS {
                    root.call(want(workspace, HASH)).await.unwrap();
                }
                started.elapsed() / WANTS
            };
            let unasked = timed(own.socket.clone(), "workspace-1").await;
            let asked = timed(accounts.ada.clone(), "workspace-ada").await;
            eprintln!("one want: {unasked:?} for this server's own account, {asked:?} asking the daemon");
        });
    }
}
