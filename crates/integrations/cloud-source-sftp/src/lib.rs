//! SFTP accounts as a [`cloud_source::CloudSource`].
//!
//! SFTP is an SSH subsystem on a server a person already runs; there is no
//! provider page and no token. What this crate adds over the protocol:
//!
//! - **The server's host key is pinned.** The first connection reports the
//!   key's SHA-256 fingerprint ([`SftpSource::host_key`]), a person confirms
//!   it, and every later connection is refused unless the server presents the
//!   same key ([`SftpConfig::host_key`], [`cloud_source::Error::ServerIdentityChanged`]).
//! - **Uploads resume.** A file is written in chunks to a temporary name and
//!   renamed into place when its last byte arrives; the session state names
//!   the temporary file and the bytes the server has, so a restart continues
//!   from there ([`cloud_source::UploadSession::state`]).
//! - **Reads are ranged.** SFTP reads at an offset, so a hydrating read pays
//!   only for the range a person opens.
//! - **Changes are polled.** SFTP has no change feed; a file's revision is its
//!   size and modification time ([`cloud_source::path::revision_of`]).

#![allow(
    clippy::missing_errors_doc,
    reason = "every fallible method returns the provider-neutral cloud_source::Error documented on the type"
)]

use std::future::Future;
use std::io::{Read, SeekFrom};
use std::ops::Range;
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, UNIX_EPOCH};

use cloud_source::{
    Capabilities, ChangeFeed, CloudSource, Credential, CredentialSource, Download, Error, Item,
    ItemId, ItemKind, Notify, Result, Revision, Support, UploadSession, UploadState, UploadTarget,
    path,
};
use russh::keys::{HashAlg, PrivateKey, PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh_sftp::client::SftpSession;
use russh_sftp::protocol::{FileAttributes, OpenFlags, StatusCode};
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
use url::Url;

#[cfg(feature = "fake-server")]
pub mod fake;

pub const DEFAULT_UPLOAD_CHUNK: u64 = 8 * 1024 * 1024;
pub const DEFAULT_PORT: u16 = 22;

/// What a person pasted as the secret: the account's password, or the private
/// key itself (PEM/OpenSSH text), never a second copy of either.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SftpAuth {
    Password,
    Key,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SftpConfig {
    /// `ssh://host:port`: the server and the port its SSH daemon answers on.
    pub server: Url,
    /// The folder inside that server's filesystem the account mounts; empty
    /// for the login's home directory as the server reports it.
    #[serde(default)]
    pub root: String,
    pub auth: SftpAuth,
    /// The server key's fingerprint (`SHA256:…`), confirmed once by a person.
    /// Without it no connection is made.
    #[serde(default)]
    pub host_key: Option<String>,
    pub upload_chunk: u64,
}

impl SftpConfig {
    pub fn new(server: Url) -> Self {
        Self {
            server,
            root: String::new(),
            auth: SftpAuth::Password,
            host_key: None,
            upload_chunk: DEFAULT_UPLOAD_CHUNK,
        }
    }

    pub fn host(&self) -> Option<&str> {
        self.server.host_str()
    }

    pub fn port(&self) -> u16 {
        self.server.port().unwrap_or(DEFAULT_PORT)
    }
}

/// Why an account cannot be mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    NotFiles,
    /// No server address, one that is not `ssh://`, one carrying a login or a
    /// query, or no sign-in that can be used.
    InvalidConfiguration,
}

/// The mount configuration and login name of an SFTP account. The address
/// must be `ssh://host[:port]` with no user name, password or query in it:
/// the sign-in lives in the workspace's vault, not in the address.
pub fn config_for_account(
    type_id: &str,
    config: &serde_json::Value,
) -> Result<(SftpConfig, String), AccountError> {
    if type_id != crate::TYPE_ID {
        return Err(AccountError::NotFiles);
    }
    let text = |key: &str| config.get(key).and_then(serde_json::Value::as_str);
    let address = text("server_url").ok_or(AccountError::InvalidConfiguration)?;
    // The address names the server alone: what follows its host is nothing or one root. A path
    // such as `../` is refused here, before `Url` folds it away, since a root the person chose
    // belongs in `root` and never in an address that signs in.
    if address
        .strip_prefix("ssh://")
        .and_then(|rest| rest.split_once('/'))
        .is_some_and(|(_, path)| !path.is_empty())
    {
        return Err(AccountError::InvalidConfiguration);
    }
    let url = Url::parse(address).map_err(|_| AccountError::InvalidConfiguration)?;
    if url.scheme() != "ssh"
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AccountError::InvalidConfiguration);
    }
    let username = text("username").unwrap_or_default().to_owned();
    if username.is_empty() || username.len() > 256 {
        return Err(AccountError::InvalidConfiguration);
    }
    let mut mount = SftpConfig::new(url);
    text("root")
        .unwrap_or_default()
        .trim_end_matches('/')
        .clone_into(&mut mount.root);
    mount.auth = match text("auth") {
        None | Some("password") => SftpAuth::Password,
        Some("key") => SftpAuth::Key,
        Some(_) => return Err(AccountError::InvalidConfiguration),
    };
    mount.host_key = text("host_key").map(ToOwned::to_owned);
    Ok((mount, username))
}

pub const TYPE_ID: &str = "sftp";

/// The SSH client's handler: the one place the server's identity is judged.
struct KeyCheck {
    expected: Option<String>,
    seen: Arc<Mutex<Option<String>>>,
}

impl russh::client::Handler for KeyCheck {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let fingerprint = match key {
            PublicKeyOrCertificate::PublicKey { key, .. } => {
                key.fingerprint(HashAlg::Sha256).to_string()
            }
            PublicKeyOrCertificate::Certificate(cert) => {
                cert.public_key().fingerprint(HashAlg::Sha256).to_string()
            }
        };
        if let Ok(mut seen) = self.seen.lock() {
            *seen = Some(fingerprint.clone());
        }
        Ok(self.expected.as_deref() == Some(fingerprint.as_str()))
    }
}

struct Connection {
    session: SftpSession,
    /// The SSH session behind the SFTP channel; dropping it closes both.
    _ssh: russh::client::Handle<KeyCheck>,
}

/// A mounted SFTP account. Cloning shares the connection, the runtime and the
/// credential source.
pub struct SftpSource {
    config: SftpConfig,
    credentials: Arc<dyn CredentialSource>,
    runtime: Arc<tokio::runtime::Runtime>,
    connection: Mutex<Option<Arc<Connection>>>,
}

impl SftpSource {
    /// A source for `config` signing in with `credentials`. No connection is
    /// made until the first call.
    pub fn new(config: SftpConfig, credentials: Arc<dyn CredentialSource>) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("tilo-sftp")
            .build()
            .map_err(|_| Error::InvalidResponse("client build"))?;
        Ok(Self {
            config,
            credentials,
            runtime: Arc::new(runtime),
            connection: Mutex::new(None),
        })
    }

    pub fn config(&self) -> &SftpConfig {
        &self.config
    }

    fn block_on<F: Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    /// The server's key fingerprint, read from a connection that is not kept.
    /// The account flow shows it to the person, who confirms it before it is
    /// written into the account's settings.
    pub fn host_key(&self) -> Result<String> {
        host_key_of(&self.config.server)
    }

    fn address(&self) -> (String, u16) {
        (
            self.config.host().unwrap_or_default().to_owned(),
            self.config.port(),
        )
    }

    async fn connect(&self) -> Result<Connection> {
        let Some(expected) = self.config.host_key.clone() else {
            return Err(Error::Unsupported(
                "the server's host key is not confirmed yet",
            ));
        };
        let credential = self.credentials.credential()?;
        let Credential::Basic { username, password } = credential else {
            return Err(Error::Unsupported("session credentials"));
        };
        let handler = KeyCheck {
            expected: Some(expected),
            seen: Arc::new(Mutex::new(None)),
        };
        let mut ssh = match russh::client::connect(
            Arc::new(russh::client::Config::default()),
            self.address(),
            handler,
        )
        .await
        {
            Ok(ssh) => ssh,
            Err(russh::Error::UnknownKey) => return Err(Error::ServerIdentityChanged),
            Err(error) => return Err(transport(error)),
        };
        let auth = match self.config.auth {
            SftpAuth::Password => ssh.authenticate_password(username, password.as_str()).await,
            SftpAuth::Key => {
                let Ok(key) = PrivateKey::from_openssh(password.as_str()) else {
                    self.credentials.rejected();
                    return Err(Error::Unauthorized);
                };
                ssh.authenticate_publickey(
                    username,
                    PrivateKeyWithHashAlg::new(Arc::new(key), None),
                )
                .await
            }
        }
        .map_err(transport)?;
        if !auth.success() {
            self.credentials.rejected();
            return Err(Error::Unauthorized);
        }
        let channel = ssh.channel_open_session().await.map_err(transport)?;
        channel
            .request_subsystem(true, "sftp")
            .await
            .map_err(transport)?;
        let session = SftpSession::new(channel.into_stream())
            .await
            .map_err(sftp_error)?;
        Ok(Connection { session, _ssh: ssh })
    }

    fn connection(&self) -> Result<Arc<Connection>> {
        let mut slot = self
            .connection
            .lock()
            .map_err(|_| Error::InvalidResponse("connection state"))?;
        if let Some(connection) = slot.as_ref() {
            return Ok(Arc::clone(connection));
        }
        let connection = Arc::new(self.block_on(self.connect())?);
        *slot = Some(Arc::clone(&connection));
        drop(slot);
        Ok(connection)
    }

    /// Forget the connection so the next call dials again, after one the
    /// server no longer has.
    fn disconnect(&self) {
        if let Ok(mut slot) = self.connection.lock() {
            *slot = None;
        }
    }

    /// Run `request` on the connection, dialling again once when the server
    /// had closed it: a mount that outlives a server restart keeps working.
    fn with<T>(&self, mut request: impl FnMut(&SftpSession) -> Result<T>) -> Result<T> {
        let connection = self.connection()?;
        match request(&connection.session) {
            Err(error) if connection_lost(&error) => {
                self.disconnect();
                request(&self.connection()?.session)
            }
            result => result,
        }
    }

    fn remote(&self, id: &ItemId) -> String {
        let remote = path::remote_path(&self.config.root, id);
        // The login's own home is the account's root: the server names it
        // with nothing, the SFTP calls that read it with `.`.
        if remote.is_empty() {
            ".".to_owned()
        } else {
            remote
        }
    }

    fn item_at(id: &ItemId, metadata: &FileAttributes) -> Item {
        let folder = metadata.is_dir();
        let size = metadata.size.unwrap_or(0);
        let modified = metadata
            .mtime
            .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(u64::from(seconds))));
        Item {
            id: id.clone(),
            parents: if id.as_str().is_empty() {
                Vec::new()
            } else {
                vec![path::parent_of(id)]
            },
            name: path::name_of(id).to_owned(),
            kind: if folder {
                ItemKind::Folder
            } else {
                ItemKind::File
            },
            size: (!folder).then_some(size),
            modified,
            revision: Some(path::revision_of(size, modified)),
            hashes: Vec::new(),
            mime: None,
        }
    }

    fn stat_sync(&self, session: &SftpSession, id: &ItemId) -> Result<Item> {
        let metadata = self
            .block_on(session.metadata(self.remote(id)))
            .map_err(sftp_error)?;
        Ok(Self::item_at(id, &metadata))
    }

    /// Refuse a write whose item is no longer at `expect`. These protocols
    /// have no conditional write of their own, so this compares before the
    /// bytes go out; a change in between is not detected.
    fn check_revision(
        &self,
        session: &SftpSession,
        id: &ItemId,
        expect: Option<&Revision>,
    ) -> Result<()> {
        let Some(expect) = expect else {
            return Ok(());
        };
        let current = self.stat_sync(session, id)?;
        if current.revision.as_ref() == Some(expect) {
            Ok(())
        } else {
            Err(Error::Conflict {
                current: current.revision,
            })
        }
    }

    fn exists(&self, id: &ItemId) -> Result<bool> {
        match self.stat(id) {
            Ok(_) => Ok(true),
            Err(Error::NotFound) => Ok(false),
            Err(error) => Err(error),
        }
    }
}

/// Check what a person typed for an SFTP account before it is kept: the
/// server's key is the one shown to them, and the server takes that user name
/// and secret. Answers words a person can act on; the secret never appears in
/// them.
pub fn verify(
    server: &Url,
    auth: SftpAuth,
    username: &str,
    secret: &str,
    host_key: &str,
) -> std::result::Result<(), String> {
    let mut config = SftpConfig::new(server.clone());
    config.auth = auth;
    config.host_key = Some(host_key.to_owned());
    let credentials = cloud_source::StaticCredential(Credential::Basic {
        username: username.to_owned(),
        password: zeroize::Zeroizing::new(secret.to_owned()),
    });
    let source =
        SftpSource::new(config, Arc::new(credentials)).map_err(|error| error.to_string())?;
    match source.list(&source.root()) {
        Ok(_) => Ok(()),
        Err(error) => Err(sign_in_words(error, auth)),
    }
}

fn sign_in_words(error: Error, auth: SftpAuth) -> String {
    match error {
        Error::Unauthorized => if auth == SftpAuth::Key {
            "The server rejected that user name or private key."
        } else {
            "The server rejected that user name or password."
        }
        .to_owned(),
        Error::ServerIdentityChanged => {
            "The server presents a different key than the one shown.".to_owned()
        }
        Error::Offline | Error::Io(_) => "The server could not be reached.".to_owned(),
        Error::NotFound => {
            "The sign-in was accepted, but the server shows no home folder.".to_owned()
        }
        other => format!("The server refused the sign-in: {other}"),
    }
}

fn transport(error: russh::Error) -> Error {
    match error {
        russh::Error::UnknownKey => Error::ServerIdentityChanged,
        russh::Error::IO(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::ConnectionRefused
                    | std::io::ErrorKind::NotConnected
                    | std::io::ErrorKind::HostUnreachable
                    | std::io::ErrorKind::NetworkUnreachable
            ) =>
        {
            Error::Offline
        }
        russh::Error::IO(io) => Error::Io(io),
        russh::Error::ConnectionTimeout
        | russh::Error::KeepaliveTimeout
        | russh::Error::InactivityTimeout
        | russh::Error::Elapsed(_) => Error::Io(std::io::ErrorKind::TimedOut.into()),
        _ => Error::InvalidResponse("transport"),
    }
}

/// The host key fingerprint of the server at `server`, from a connection
/// that is kept for nothing: the account flow shows it to the person, who
/// confirms it before any password is sent.
pub fn host_key_of(server: &Url) -> Result<String> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(1)
        .enable_all()
        .build()
        .map_err(|_| Error::InvalidResponse("client build"))?;
    let seen = Arc::new(Mutex::new(None));
    let handler = KeyCheck {
        expected: None,
        seen: Arc::clone(&seen),
    };
    let address = (
        server.host_str().unwrap_or_default().to_owned(),
        server.port().unwrap_or(DEFAULT_PORT),
    );
    // No key is accepted, so the handshake stops right after the key was
    // seen; that refusal is the probe's expected outcome.
    match runtime.block_on(russh::client::connect(
        Arc::new(russh::client::Config::default()),
        address,
        handler,
    )) {
        Err(error) if !matches!(error, russh::Error::UnknownKey) => {
            return Err(transport(error));
        }
        _ => {}
    }
    let fingerprint = seen
        .lock()
        .ok()
        .and_then(|seen| seen.clone())
        .ok_or(Error::InvalidResponse("host key"))?;
    Ok(fingerprint)
}

fn sftp_error(error: russh_sftp::client::error::Error) -> Error {
    match error {
        russh_sftp::client::error::Error::Status(status) => match status.status_code {
            StatusCode::NoSuchFile | StatusCode::Eof => Error::NotFound,
            StatusCode::PermissionDenied => Error::Forbidden,
            StatusCode::OpUnsupported => Error::Unsupported("server operation"),
            StatusCode::NoConnection | StatusCode::ConnectionLost => Error::Offline,
            StatusCode::Failure | StatusCode::BadMessage | StatusCode::Ok => {
                Error::InvalidResponse("sftp status")
            }
        },
        russh_sftp::client::error::Error::Timeout => Error::Io(std::io::ErrorKind::TimedOut.into()),
        russh_sftp::client::error::Error::IO(message) => Error::Io(std::io::Error::other(message)),
        other => Error::InvalidResponse(if other.to_string().is_empty() {
            "sftp"
        } else {
            "sftp answer"
        }),
    }
}

fn connection_lost(error: &Error) -> bool {
    matches!(error, Error::Io(_))
}

/// A file body read at an offset, driven from the caller's thread so no
/// worker of the runtime is parked on a person's slow read.
struct SftpBody {
    runtime: Arc<tokio::runtime::Runtime>,
    file: russh_sftp::client::fs::File,
    remaining: u64,
}

impl Read for SftpBody {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let want = usize::try_from(
            self.remaining
                .min(u64::try_from(out.len()).unwrap_or(u64::MAX)),
        )
        .unwrap_or(out.len());
        let Some(target) = out.get_mut(..want) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "read buffer",
            ));
        };
        let read = self
            .runtime
            .block_on(async { self.file.read(target).await })?;
        if read == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "body cut short",
            ));
        }
        self.remaining = self
            .remaining
            .saturating_sub(u64::try_from(read).unwrap_or(u64::MAX));
        Ok(read)
    }
}

#[derive(Serialize, Deserialize)]
struct ResumeState {
    target: UploadTarget,
    temp: String,
    offset: u64,
}

/// An upload writing chunks at its offset into a temporary name; the last
/// chunk's [`UploadSession::finish`] renames it into place.
struct SftpUpload {
    runtime: Arc<tokio::runtime::Runtime>,
    connection: Arc<Connection>,
    file: Option<russh_sftp::client::fs::File>,
    root: String,
    target: UploadTarget,
    temp: String,
    offset: u64,
    size: u64,
}

impl SftpUpload {
    fn path(&self, target: &UploadTarget) -> Option<String> {
        match target {
            UploadTarget::Replace { id, .. } => Some(path::remote_path(&self.root, id)),
            UploadTarget::Create { parent, name } => {
                path::child_of(parent, name).map(|id| path::remote_path(&self.root, &id))
            }
        }
    }
}

impl UploadSession for SftpUpload {
    fn offset(&self) -> u64 {
        self.offset
    }

    fn state(&self) -> Option<UploadState> {
        let state = ResumeState {
            target: self.target.clone(),
            temp: self.temp.clone(),
            offset: self.offset,
        };
        serde_json::to_string(&state).ok().map(UploadState)
    }

    fn write_chunk(&mut self, data: Box<dyn Read + Send>, len: u64) -> Result<()> {
        let Some(file) = self.file.as_mut() else {
            return Err(Error::SessionExpired);
        };
        let mut buffer = Vec::new();
        data.take(len)
            .read_to_end(&mut buffer)
            .map_err(|_| Error::InvalidResponse("upload body"))?;
        if u64::try_from(buffer.len()).unwrap_or(u64::MAX) != len {
            return Err(Error::InvalidResponse("upload body cut short"));
        }
        let runtime = Arc::clone(&self.runtime);
        runtime
            .block_on(async { file.write_all(&buffer).await })
            .map_err(Error::Io)?;
        self.offset = self.offset.saturating_add(len);
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<Item> {
        let runtime = Arc::clone(&self.runtime);
        let mut file = self.file.take().ok_or(Error::SessionExpired)?;
        runtime
            .block_on(async { file.flush().await })
            .map_err(Error::Io)?;
        drop(file);
        let destination = self
            .path(&self.target)
            .ok_or(Error::InvalidResponse("file name"))?;
        let session = &self.connection.session;
        // A replace lands on the name it replaces; the bytes were checked
        // before the first chunk went out.
        if matches!(&self.target, UploadTarget::Replace { .. }) {
            match runtime.block_on(session.remove_file(destination.clone())) {
                Ok(()) => {}
                Err(russh_sftp::client::error::Error::Status(status))
                    if status.status_code == StatusCode::NoSuchFile => {}
                Err(error) => return Err(sftp_error(error)),
            }
        }
        runtime
            .block_on(session.rename(self.temp.clone(), destination.clone()))
            .map_err(sftp_error)?;
        let metadata = runtime
            .block_on(session.metadata(destination))
            .map_err(sftp_error)?;
        let id = match &self.target {
            UploadTarget::Replace { id, .. } => id.clone(),
            UploadTarget::Create { parent, name } => {
                path::child_of(parent, name).ok_or(Error::InvalidResponse("file name"))?
            }
        };
        Ok(self.item_for(&id, &metadata))
    }

    fn abort(mut self: Box<Self>) -> Result<()> {
        self.file = None;
        let runtime = Arc::clone(&self.runtime);
        match runtime.block_on(self.connection.session.remove_file(self.temp.clone())) {
            Ok(()) => Ok(()),
            Err(russh_sftp::client::error::Error::Status(status))
                if status.status_code == StatusCode::NoSuchFile =>
            {
                Ok(())
            }
            Err(error) => Err(sftp_error(error)),
        }
    }
}

impl SftpUpload {
    fn item_for(&self, id: &ItemId, metadata: &FileAttributes) -> Item {
        let size = metadata.size.unwrap_or(self.size);
        let modified = metadata
            .mtime
            .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(u64::from(seconds))));
        Item {
            id: id.clone(),
            parents: vec![path::parent_of(id)],
            name: path::name_of(id).to_owned(),
            kind: ItemKind::File,
            size: Some(size),
            modified,
            revision: Some(path::revision_of(size, modified)),
            hashes: Vec::new(),
            mime: None,
        }
    }
}

impl CloudSource for SftpSource {
    fn capabilities(&self) -> Capabilities {
        Capabilities {
            support: Support::Official,
            change_feed: ChangeFeed::Poll,
            notify: Notify::None,
            recursive_folder_revisions: false,
            revisions: false,
            hashes: Vec::new(),
            share_links: false,
            quota: false,
            trash: false,
            resumable_upload: true,
            upload_chunk: self.config.upload_chunk.max(1),
            range_reads: true,
            conditional_writes: false,
            // SFTP is one name per folder, and the server decides how it
            // compares names; a mount keeps the server's answer.
            multiple_parents: false,
            duplicate_names: false,
            case_insensitive: false,
            native_documents: false,
        }
    }

    fn root(&self) -> ItemId {
        ItemId::new("")
    }

    fn stat(&self, id: &ItemId) -> Result<Item> {
        self.with(|session| self.stat_sync(session, id))
    }

    fn list(&self, folder: &ItemId) -> Result<Vec<Item>> {
        self.with(|session| {
            let entries = self
                .block_on(session.read_dir(self.remote(folder)))
                .map_err(sftp_error)?;
            let mut items = Vec::new();
            for entry in entries {
                let name = entry.file_name();
                let Some(id) = path::child_of(folder, &name) else {
                    continue;
                };
                items.push(Self::item_at(&id, &entry.metadata()));
            }
            Ok(items)
        })
    }

    fn read(
        &self,
        id: &ItemId,
        range: Option<Range<u64>>,
        expect: Option<&Revision>,
    ) -> Result<Download> {
        let connection = self.connection()?;
        self.check_revision(&connection.session, id, expect)?;
        let metadata = self
            .block_on(connection.session.metadata(self.remote(id)))
            .map_err(sftp_error)?;
        let total = metadata.size.unwrap_or(0);
        let range = range.unwrap_or(0..total);
        if range.start > range.end || range.end > total {
            return Err(Error::InvalidResponse("range"));
        }
        let mut file = self
            .block_on(connection.session.open(self.remote(id)))
            .map_err(sftp_error)?;
        self.block_on(file.seek(SeekFrom::Start(range.start)))
            .map_err(Error::Io)?;
        let revision = Some(path::revision_of(
            total,
            metadata.mtime.and_then(|seconds| {
                UNIX_EPOCH.checked_add(Duration::from_secs(u64::from(seconds)))
            }),
        ));
        Ok(Download {
            body: Box::new(SftpBody {
                runtime: Arc::clone(&self.runtime),
                file,
                remaining: range.end.saturating_sub(range.start),
            }),
            range,
            total: Some(total),
            revision,
        })
    }

    fn begin_upload(&self, target: UploadTarget, size: u64) -> Result<Box<dyn UploadSession>> {
        let connection = self.connection()?;
        let path = match &target {
            UploadTarget::Replace { id, expect } => {
                self.check_revision(&connection.session, id, expect.as_ref())?;
                path::remote_path(&self.config.root, id)
            }
            UploadTarget::Create { parent, name } => {
                let id = path::child_of(parent, name).ok_or(Error::InvalidResponse("file name"))?;
                if self.exists(&id)? {
                    return Err(Error::AlreadyExists);
                }
                path::remote_path(&self.config.root, &id)
            }
        };
        let temp = format!("{path}.tilo-upload-{}", uuid::Uuid::new_v4().simple());
        let file = self.block_on(
            connection
                .session
                .open_with_flags(temp.clone(), OpenFlags::CREATE | OpenFlags::WRITE),
        );
        let file = file.map_err(sftp_error)?;
        Ok(Box::new(SftpUpload {
            runtime: Arc::clone(&self.runtime),
            connection,
            file: Some(file),
            root: self.config.root.clone(),
            target,
            temp,
            offset: 0,
            size,
        }))
    }

    fn resume_upload(&self, state: &UploadState) -> Result<Box<dyn UploadSession>> {
        let state: ResumeState =
            serde_json::from_str(&state.0).map_err(|_| Error::SessionExpired)?;
        let connection = self.connection()?;
        let mut file = self
            .block_on(
                connection
                    .session
                    .open_with_flags(state.temp.clone(), OpenFlags::WRITE),
            )
            .map_err(|_| Error::SessionExpired)?;
        let metadata = self
            .block_on(connection.session.metadata(state.temp.clone()))
            .map_err(|_| Error::SessionExpired)?;
        let held = metadata.size.unwrap_or(0);
        if held < state.offset {
            return Err(Error::SessionExpired);
        }
        self.block_on(file.seek(SeekFrom::Start(state.offset)))
            .map_err(Error::Io)?;
        Ok(Box::new(SftpUpload {
            runtime: Arc::clone(&self.runtime),
            connection,
            file: Some(file),
            root: self.config.root.clone(),
            target: state.target,
            temp: state.temp,
            offset: state.offset,
            size: held,
        }))
    }

    fn create_folder(&self, parent: &ItemId, name: &str) -> Result<Item> {
        let id = path::child_of(parent, name).ok_or(Error::InvalidResponse("folder name"))?;
        if self.exists(&id)? {
            return Err(Error::AlreadyExists);
        }
        self.with(|session| {
            self.block_on(session.create_dir(self.remote(&id)))
                .map_err(sftp_error)
        })?;
        self.stat(&id)
    }

    fn move_item(
        &self,
        id: &ItemId,
        new_parent: &ItemId,
        new_name: &str,
        expect: Option<&Revision>,
    ) -> Result<Item> {
        let destination =
            path::child_of(new_parent, new_name).ok_or(Error::InvalidResponse("file name"))?;
        if &destination == id {
            return self.stat(id);
        }
        let connection = self.connection()?;
        self.check_revision(&connection.session, id, expect)?;
        if self.exists(&destination)? {
            return Err(Error::AlreadyExists);
        }
        self.block_on(
            connection
                .session
                .rename(self.remote(id), self.remote(&destination)),
        )
        .map_err(sftp_error)?;
        self.stat(&destination)
    }

    fn delete(&self, id: &ItemId, expect: Option<&Revision>) -> Result<()> {
        let item = self.stat(id)?;
        let connection = self.connection()?;
        self.check_revision(&connection.session, id, expect)?;
        let result = if item.is_folder() {
            self.block_on(connection.session.remove_dir(self.remote(id)))
        } else {
            self.block_on(connection.session.remove_file(self.remote(id)))
        };
        result.map_err(sftp_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accounts_mount_only_an_ssh_address_without_secrets() {
        let (config, user) = config_for_account(
            TYPE_ID,
            &json!({"server_url": "ssh://files.example:2222", "username": "ada"}),
        )
        .unwrap();
        assert_eq!(user, "ada");
        assert_eq!(config.port(), 2222);
        for url in [
            "http://files.example/",
            "ssh://ada:pw@files.example/",
            "ssh://files.example/?token=1",
            "ssh://files.example/../",
        ] {
            assert_eq!(
                config_for_account(TYPE_ID, &json!({"server_url": url, "username": "ada"})),
                Err(AccountError::InvalidConfiguration),
                "{url}"
            );
        }
        assert_eq!(
            config_for_account("webdav", &json!({})),
            Err(AccountError::NotFiles)
        );
    }

    #[test]
    fn the_default_port_is_ssh() {
        let (config, _) = config_for_account(
            TYPE_ID,
            &json!({"server_url": "ssh://files.example/", "username": "ada"}),
        )
        .unwrap();
        assert_eq!(config.port(), 22);
        assert_eq!(config.auth, SftpAuth::Password);
    }

    #[test]
    fn an_unknown_secret_kind_is_no_configuration() {
        assert_eq!(
            config_for_account(
                TYPE_ID,
                &json!({"server_url": "ssh://h/", "username": "u", "auth": "kerberos"})
            ),
            Err(AccountError::InvalidConfiguration)
        );
    }
}
