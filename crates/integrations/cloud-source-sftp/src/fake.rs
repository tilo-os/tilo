//! An in-process SFTP server over a temporary directory, for tests.
//!
//! It speaks the real protocol: an SSH server (`russh`) with password
//! authentication and the SFTP subsystem (`russh-sftp`) over a plain local
//! directory. Nothing binds outside loopback, nothing needs root, and it is
//! gone with [`FakeSftp`].
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::struct_field_names,
    clippy::unnecessary_wraps,
    reason = "test support: a failed setup call panics as the test's report, and the names mirror the protocol"
)]

use std::collections::HashMap;
use std::fs;
use std::io::{Read as _, Seek as _, SeekFrom, Write as _};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use russh::keys::{Algorithm, HashAlg, PrivateKey};
use russh::server::{Auth, ChannelOpenHandle, Msg, Server as _, Session};
use russh::{Channel, ChannelId};
use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, Status, StatusCode, Version,
};
use russh_sftp::server::Handler as Stringr;
use tokio::net::TcpListener;

pub const USER: &str = "ada";
pub const PASSWORD: &str = "conformance-password";
pub const WRONG_PASSWORD: &str = "wrong-password";

/// A running SFTP server over a temporary directory.
pub struct FakeSftp {
    address: SocketAddr,
    fingerprint: String,
    root: tempfile::TempDir,
    runtime: Option<Arc<tokio::runtime::Runtime>>,
    _shutdown: russh::server::RunningServerHandle,
}

impl Drop for FakeSftp {
    fn drop(&mut self) {
        // A test may drop the server from inside an async test, where a runtime
        // that blocks while shutting down would panic.
        if let Some(runtime) = self.runtime.take()
            && let Ok(runtime) = Arc::try_unwrap(runtime)
        {
            runtime.shutdown_background();
        }
    }
}

impl FakeSftp {
    /// A server on a free loopback port with a fresh host key and an empty
    /// directory.
    pub fn start() -> Self {
        let runtime = Arc::new(
            tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .thread_name("fake-sftp")
                .build()
                .expect("runtime"),
        );
        let root = tempfile::tempdir().expect("temporary directory");
        let key = PrivateKey::random(&mut rand::rng(), Algorithm::Ed25519).expect("host key");
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let config = Arc::new(russh::server::Config {
            auth_rejection_time: Duration::from_millis(1),
            auth_rejection_time_initial: Some(Duration::from_millis(0)),
            keys: vec![key],
            ..Default::default()
        });
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).expect("listener");
        listener.set_nonblocking(true).expect("nonblocking");
        let address = listener.local_addr().expect("address");
        let (handle_tx, handle_rx) = std::sync::mpsc::sync_channel(1);
        let root_path = root.path().to_owned();
        runtime.spawn(async move {
            let listener = TcpListener::from_std(listener).expect("tokio listener");
            let mut server = Server {
                root: root_path,
                clients: Arc::new(Mutex::new(HashMap::new())),
            };
            let running = server.run_on_socket(config, &listener);
            let _ = handle_tx.send(running.handle());
            let _ = running.await;
        });
        let shutdown = handle_rx.recv().expect("server started");
        Self {
            address,
            fingerprint,
            root,
            runtime: Some(runtime),
            _shutdown: shutdown,
        }
    }

    /// `ssh://127.0.0.1:<port>/`, the address an account names.
    pub fn url(&self) -> url::Url {
        url::Url::parse(&format!("ssh://{}/", self.address)).expect("url")
    }

    pub fn address(&self) -> SocketAddr {
        self.address
    }

    /// The SHA-256 fingerprint a person confirms.
    pub fn fingerprint(&self) -> &str {
        &self.fingerprint
    }

    pub fn root(&self) -> &Path {
        self.root.path()
    }
}

struct Server {
    root: PathBuf,
    clients: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}

impl russh::server::Server for Server {
    type Handler = SessionHandler;

    fn new_client(&mut self, _: Option<SocketAddr>) -> Self::Handler {
        SessionHandler {
            root: self.root.clone(),
            clients: Arc::clone(&self.clients),
        }
    }
}

struct SessionHandler {
    root: PathBuf,
    clients: Arc<Mutex<HashMap<ChannelId, Channel<Msg>>>>,
}

impl russh::server::Handler for SessionHandler {
    type Error = russh::Error;

    async fn auth_password(&mut self, user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(if user == USER && password == PASSWORD {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    /// Any key of the account's name is accepted: what a test signs in with
    /// is the account, not a particular key.
    async fn auth_publickey(
        &mut self,
        user: &str,
        _key: russh::server::VerifiedPublicKey<'_>,
    ) -> Result<Auth, Self::Error> {
        Ok(if user == USER {
            Auth::Accept
        } else {
            Auth::reject()
        })
    }

    async fn channel_open_session(
        &mut self,
        channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        if let Ok(mut clients) = self.clients.lock() {
            clients.insert(channel.id(), channel);
        }
        reply.accept().await;
        Ok(())
    }

    async fn subsystem_request(
        &mut self,
        channel_id: ChannelId,
        name: &str,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        if name != "sftp" {
            session.channel_failure(channel_id)?;
            return Ok(());
        }
        let channel = self
            .clients
            .lock()
            .ok()
            .and_then(|mut c| c.remove(&channel_id));
        let Some(channel) = channel else {
            session.channel_failure(channel_id)?;
            return Ok(());
        };
        session.channel_success(channel_id)?;
        let files = Files::new(self.root.clone());
        russh_sftp::server::run(channel.into_stream(), files).await;
        Ok(())
    }
}

fn status(id: u32, code: StatusCode) -> Status {
    Status {
        id,
        status_code: code,
        error_message: code.to_string(),
        language_tag: "en-US".to_owned(),
    }
}

fn ok(id: u32) -> Result<Status, StatusCode> {
    Ok(status(id, StatusCode::Ok))
}

/// One SFTP session's view of a directory.
struct Files {
    root: PathBuf,
    files: HashMap<u32, fs::File>,
    dirs: HashMap<u32, Vec<File>>,
    next: u32,
}

impl Files {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            files: HashMap::new(),
            dirs: HashMap::new(),
            next: 1,
        }
    }

    fn handle(&mut self) -> u32 {
        let handle = self.next;
        self.next = self.next.wrapping_add(1).max(1);
        handle
    }

    /// The path `name` names under the root, refused outside it.
    fn path(&self, name: &str) -> Result<PathBuf, StatusCode> {
        let name = name.trim_start_matches('/');
        if name.split('/').any(|part| part == "..") {
            return Err(StatusCode::PermissionDenied);
        }
        Ok(self.root.join(name))
    }

    fn attrs(path: &Path) -> Result<FileAttributes, StatusCode> {
        let metadata = fs::metadata(path).map_err(|_| StatusCode::NoSuchFile)?;
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|since| u32::try_from(since.as_secs()).unwrap_or(u32::MAX));
        let mut attrs = FileAttributes {
            size: Some(metadata.len()),
            mtime: modified,
            atime: modified,
            ..FileAttributes::default()
        };
        attrs.set_dir(metadata.is_dir());
        attrs.set_regular(metadata.is_file());
        Ok(attrs)
    }
}

impl Stringr for Files {
    type Error = StatusCode;

    fn unimplemented(&self) -> Self::Error {
        StatusCode::OpUnsupported
    }

    async fn init(
        &mut self,
        _version: u32,
        _extensions: HashMap<String, String>,
    ) -> Result<Version, Self::Error> {
        Ok(Version::new())
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: russh_sftp::protocol::OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, Self::Error> {
        let path = self.path(&filename)?;
        let mut options = fs::OpenOptions::new();
        options
            .read(pflags.contains(russh_sftp::protocol::OpenFlags::READ))
            .write(pflags.contains(russh_sftp::protocol::OpenFlags::WRITE))
            .create(pflags.contains(russh_sftp::protocol::OpenFlags::CREATE))
            .truncate(pflags.contains(russh_sftp::protocol::OpenFlags::TRUNCATE))
            .append(pflags.contains(russh_sftp::protocol::OpenFlags::APPEND));
        let file = options.open(path).map_err(|_| StatusCode::Failure)?;
        let handle = self.handle();
        self.files.insert(handle, file);
        Ok(Handle {
            id,
            handle: handle.to_string(),
        })
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, Self::Error> {
        let key = Self::handle_of(&handle)?;
        self.files.remove(&key);
        ok(id)
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, Self::Error> {
        let key = Self::handle_of(&handle)?;
        let file = self.files.get_mut(&key).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| StatusCode::Failure)?;
        let mut data = vec![0; len as usize];
        let read = file.read(&mut data).map_err(|_| StatusCode::Failure)?;
        if read == 0 {
            return Err(StatusCode::Eof);
        }
        data.truncate(read);
        Ok(Data { id, data })
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, Self::Error> {
        let key = Self::handle_of(&handle)?;
        let file = self.files.get_mut(&key).ok_or(StatusCode::Failure)?;
        file.seek(SeekFrom::Start(offset))
            .map_err(|_| StatusCode::Failure)?;
        file.write_all(&data).map_err(|_| StatusCode::Failure)?;
        ok(id)
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        self.stat(id, path).await
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, Self::Error> {
        let path = self.path(&path)?;
        let attrs = Self::attrs(&path)?;
        Ok(Attrs { id, attrs })
    }

    async fn fstat(&mut self, id: u32, handle: String) -> Result<Attrs, Self::Error> {
        let key = Self::handle_of(&handle)?;
        let file = self.files.get_mut(&key).ok_or(StatusCode::Failure)?;
        let metadata = file.metadata().map_err(|_| StatusCode::Failure)?;
        let attrs = FileAttributes {
            size: Some(metadata.len()),
            ..FileAttributes::default()
        };
        Ok(Attrs { id, attrs })
    }

    async fn setstat(
        &mut self,
        id: u32,
        _path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        ok(id)
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        _handle: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        ok(id)
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, Self::Error> {
        let path = self.path(&path)?;
        let mut entries = Vec::new();
        for entry in fs::read_dir(&path).map_err(|_| StatusCode::NoSuchFile)? {
            let entry = entry.map_err(|_| StatusCode::Failure)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let attrs = Self::attrs(&entry.path())?;
            entries.push(File::new(name, attrs));
        }
        let handle = self.handle();
        self.dirs.insert(handle, entries);
        Ok(Handle {
            id,
            handle: handle.to_string(),
        })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, Self::Error> {
        let key = Self::handle_of(&handle)?;
        let mut entries = self.dirs.remove(&key).ok_or(StatusCode::Eof)?;
        if entries.is_empty() {
            return Err(StatusCode::Eof);
        }
        let name = std::mem::take(&mut entries);
        self.dirs.insert(key, Vec::new());
        Ok(Name { id, files: name })
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, Self::Error> {
        let path = self.path(&filename)?;
        fs::remove_file(path).map_err(|_| StatusCode::Failure)?;
        ok(id)
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, Self::Error> {
        let path = self.path(&path)?;
        fs::create_dir(path).map_err(|_| StatusCode::Failure)?;
        ok(id)
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, Self::Error> {
        let path = self.path(&path)?;
        fs::remove_dir(path).map_err(|_| StatusCode::Failure)?;
        ok(id)
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, Self::Error> {
        let name = path;
        Ok(Name {
            id,
            files: vec![File::dummy(if name.is_empty() {
                "/".to_owned()
            } else {
                name
            })],
        })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, Self::Error> {
        let from = self.path(&oldpath)?;
        let to = self.path(&newpath)?;
        fs::rename(from, to).map_err(|_| StatusCode::Failure)?;
        ok(id)
    }
}

impl Files {
    fn handle_of(handle: &str) -> Result<u32, StatusCode> {
        handle.parse().map_err(|_| StatusCode::Failure)
    }
}
