//! FTPS accounts as a [`cloud_source::CloudSource`].
//!
//! FTPS here is **explicit TLS** (the server starts in plain FTP and the
//! client sends `AUTH TLS`), never implicit and never plaintext. A server
//! that offers no `AUTH TLS` is refused with the reason, not read from: a
//! password over plain FTP is a password given away.
//!
//! - **Certificate validation** is the system trust store's, through Tilo's
//!   one TLS configuration ([`tilo_net::client_config`]).
//! - **Reads are ranged** with `REST` before `RETR`, so a hydrating read
//!   pays only for the range a person opens.
//! - **Uploads are single transfers.** FTP has no resumable store, so a
//!   chunk stream is written once through `STOR`; a dropped upload starts
//!   again. The size and modification time are the revision.
//! - **Changes are polled.** There is no change feed.

#![allow(
    clippy::missing_errors_doc,
    reason = "every fallible method returns the provider-neutral cloud_source::Error documented on the type"
)]

use std::io::{Read, Seek};
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::UNIX_EPOCH;

use cloud_source::{
    Capabilities, ChangeFeed, CloudSource, Credential, CredentialSource, Download, Error, Item,
    ItemId, ItemKind, Notify, Result, Revision, Support, UploadSession, UploadState, UploadTarget,
    path,
};

use suppaftp::Status;
use suppaftp::list::{File as Listing, ListParser};
use suppaftp::types::{FileType, FtpError, Response};
use suppaftp::{RustlsConnector, RustlsFtpStream};
use url::Url;

pub const TYPE_ID: &str = "ftps";
pub const DEFAULT_PORT: u16 = 21;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct FtpsConfig {
    /// `ftps://host:port`: explicit TLS. `ftp://` is not an FTPS server and
    /// is refused when the account is read.
    pub server: Url,
    /// The folder inside the login's home the account mounts.
    #[serde(default)]
    pub root: String,
}

impl FtpsConfig {
    pub fn new(server: Url) -> Self {
        Self {
            server,
            root: String::new(),
        }
    }

    fn host(&self) -> Option<&str> {
        self.server.host_str()
    }

    fn port(&self) -> u16 {
        self.server.port().unwrap_or(DEFAULT_PORT)
    }
}

/// Why an account cannot be mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    NotFiles,
    /// A server address that is not `ftps://host[:port]`, carries a login or
    /// a query, or names no host.
    InvalidConfiguration,
    /// A `ftp://` address: plain FTP sends the password where anyone on the
    /// way can read it.
    PlainFtp,
}

pub fn config_for_account(
    type_id: &str,
    config: &serde_json::Value,
) -> std::result::Result<(FtpsConfig, String), AccountError> {
    if type_id != TYPE_ID {
        return Err(AccountError::NotFiles);
    }
    let text = |key: &str| config.get(key).and_then(serde_json::Value::as_str);
    let url = Url::parse(text("server_url").ok_or(AccountError::InvalidConfiguration)?)
        .map_err(|_| AccountError::InvalidConfiguration)?;
    if url.scheme() == "ftp" {
        return Err(AccountError::PlainFtp);
    }
    if url.scheme() != "ftps"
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
    let mut mount = FtpsConfig::new(url);
    text("root")
        .unwrap_or_default()
        .trim_end_matches('/')
        .clone_into(&mut mount.root);
    Ok((mount, username))
}

/// A mounted FTPS account. The control connection is reused across calls and
/// dialled again after the server closed it.
pub struct FtpsSource {
    config: FtpsConfig,
    credentials: Arc<dyn CredentialSource>,
    /// Test support: certificate authorities in place of the system's.
    tls: Option<Arc<rustls::ClientConfig>>,
    connection: Mutex<Option<RustlsFtpStream>>,
}

impl FtpsSource {
    pub fn new(config: FtpsConfig, credentials: Arc<dyn CredentialSource>) -> Result<Self> {
        tilo_net::install_crypto_provider();
        Ok(Self {
            config,
            credentials,
            tls: None,
            connection: Mutex::new(None),
        })
    }

    /// A source that trusts `roots` in place of the system's authorities.
    /// Tests use it for an in-process server's own certificate; a mount never
    /// creates one.
    #[cfg(feature = "test-support")]
    pub fn trusting(
        config: FtpsConfig,
        credentials: Arc<dyn CredentialSource>,
        tls: rustls::ClientConfig,
    ) -> Result<Self> {
        tilo_net::install_crypto_provider();
        Ok(Self {
            config,
            credentials,
            tls: Some(Arc::new(tls)),
            connection: Mutex::new(None),
        })
    }

    pub fn config(&self) -> &FtpsConfig {
        &self.config
    }

    fn tls(&self) -> Result<Arc<rustls::ClientConfig>> {
        match &self.tls {
            Some(tls) => Ok(Arc::clone(tls)),
            None => tilo_net::client_config()
                .map(Arc::new)
                .map_err(|_| Error::InvalidResponse("tls configuration")),
        }
    }

    fn open(&self) -> Result<RustlsFtpStream> {
        let credential = self.credentials.credential()?;
        let Credential::Basic { username, password } = credential else {
            return Err(Error::Unsupported("session credentials"));
        };
        let host = self.config.host().ok_or(Error::NotFound)?.to_owned();
        let ftp =
            RustlsFtpStream::connect((host.as_str(), self.config.port())).map_err(transport)?;
        let connector = RustlsConnector::from(self.tls()?);
        let mut ftp = ftp
            .into_secure(connector, &host)
            .map_err(|error| secure(error, &self.credentials))?;
        ftp.login(username.as_str(), password.as_str())
            .map_err(|error| login(error, &self.credentials))?;
        ftp.transfer_type(FileType::Binary).map_err(ftp_error)?;
        Ok(ftp)
    }

    /// Run `request` on the control connection, dialling again once when the
    /// server had closed it.
    fn with<T>(&self, mut request: impl FnMut(&mut RustlsFtpStream) -> Result<T>) -> Result<T> {
        for attempt in 0..2 {
            let mut guard = self
                .connection
                .lock()
                .map_err(|_| Error::InvalidResponse("connection state"))?;
            if guard.is_none() {
                *guard = Some(self.open()?);
            }
            let Some(ftp) = guard.as_mut() else {
                return Err(Error::InvalidResponse("connection state"));
            };
            match request(ftp) {
                Err(error) if attempt == 0 && connection_lost(&error) => {
                    *guard = None;
                }
                result => return result,
            }
        }
        Err(Error::Offline)
    }

    fn remote(&self, id: &ItemId) -> String {
        path::remote_path(&self.config.root, id)
    }

    fn item_at(id: &ItemId, listing: &Listing) -> Item {
        let folder = listing.is_directory();
        let size = u64::try_from(listing.size()).unwrap_or(0);
        let modified = listing.modified();
        let modified = (modified != UNIX_EPOCH).then_some(modified);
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

    fn stat_on(&self, ftp: &mut RustlsFtpStream, id: &ItemId) -> Result<Item> {
        let remote = self.remote(id);
        let argument = (!remote.is_empty()).then_some(remote.as_str());
        if let Ok(line) = ftp.mlst(argument)
            && let Ok(listing) = ListParser::parse_mlst(&line)
        {
            return Ok(Self::item_at(id, &listing));
        }
        // No MLST: a file answers SIZE, and a folder is what its parent list
        // names as one.
        if let Ok(size) = ftp.size(remote.as_str()) {
            let size = u64::try_from(size).unwrap_or(0);
            return Ok(Item {
                id: id.clone(),
                parents: vec![path::parent_of(id)],
                name: path::name_of(id).to_owned(),
                kind: ItemKind::File,
                size: Some(size),
                modified: None,
                revision: Some(path::revision_of(size, None)),
                hashes: Vec::new(),
                mime: None,
            });
        }
        let parent = path::parent_of(id);
        let name = path::name_of(id).to_owned();
        let entries = list_on(ftp, &self.remote(&parent))?;
        let listing = entries
            .into_iter()
            .find(|entry| entry.name() == name)
            .ok_or(Error::NotFound)?;
        Ok(Self::item_at(id, &listing))
    }

    fn check_revision(
        &self,
        ftp: &mut RustlsFtpStream,
        id: &ItemId,
        expect: Option<&Revision>,
    ) -> Result<()> {
        let Some(expect) = expect else {
            return Ok(());
        };
        let current = self.stat_on(ftp, id)?;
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

/// Every entry of `folder`, by MLSD where the server has it and by the
/// POSIX or DOS LIST format otherwise.
fn list_on(ftp: &mut RustlsFtpStream, folder: &str) -> Result<Vec<Listing>> {
    // An empty argument means the login's home, which FTP states by leaving
    // the argument out.
    let argument = (!folder.is_empty()).then_some(folder);
    if let Ok(lines) = ftp.mlsd(argument) {
        return Ok(lines
            .iter()
            .filter_map(|line| ListParser::parse_mlsd(line).ok())
            .collect());
    }
    let lines = ftp.list(argument).map_err(ftp_error)?;
    Ok(lines
        .iter()
        .filter_map(|line| {
            ListParser::parse_posix(line)
                .or_else(|_| ListParser::parse_dos(line))
                .ok()
        })
        .collect())
}

/// A body streamed from `RETR`; dropping it lets suppaftp finish the transfer
/// on a best-effort basis.
struct FtpsBody {
    stream: Box<dyn Read + Send>,
    remaining: u64,
}

impl Read for FtpsBody {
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
        let read = self.stream.read(target)?;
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

struct FtpsUpload {
    ftp: RustlsFtpStream,
    /// The bytes so far, staged locally: FTP has no resumable store, so the
    /// server is written once, from the first byte.
    spool: Option<tempfile::NamedTempFile>,
    root: String,
    target: UploadTarget,
    temp: String,
    offset: u64,
}

impl FtpsUpload {
    fn destination(&self) -> Result<String> {
        match &self.target {
            UploadTarget::Replace { id, .. } => Ok(path::remote_path(&self.root, id)),
            UploadTarget::Create { parent, name } => path::child_of(parent, name)
                .map(|id| path::remote_path(&self.root, &id))
                .ok_or(Error::InvalidResponse("file name")),
        }
    }
}

impl UploadSession for FtpsUpload {
    fn offset(&self) -> u64 {
        self.offset
    }

    fn state(&self) -> Option<UploadState> {
        None
    }

    fn write_chunk(&mut self, data: Box<dyn Read + Send>, len: u64) -> Result<()> {
        let Some(spool) = self.spool.as_mut() else {
            return Err(Error::SessionExpired);
        };
        let written = std::io::copy(&mut data.take(len), spool)
            .map_err(|_| Error::InvalidResponse("upload body"))?;
        if written != len {
            return Err(Error::InvalidResponse("upload body cut short"));
        }
        self.offset = self.offset.saturating_add(len);
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<Item> {
        let mut spool = self.spool.take().ok_or(Error::SessionExpired)?;
        spool
            .as_file_mut()
            .seek(std::io::SeekFrom::Start(0))
            .map_err(Error::Io)?;
        self.ftp
            .put_file(self.temp.as_str(), spool.as_file_mut())
            .map_err(ftp_error)?;
        let destination = self.destination()?;
        if matches!(&self.target, UploadTarget::Replace { .. }) {
            match self.ftp.rm(destination.as_str()) {
                Ok(())
                | Err(FtpError::UnexpectedResponse(Response {
                    status: Status::FileUnavailable | Status::BadFilename,
                    ..
                })) => {}
                Err(error) => return Err(ftp_error(error)),
            }
        }
        self.ftp
            .rename(self.temp.as_str(), destination.as_str())
            .map_err(ftp_error)?;
        let id = match &self.target {
            UploadTarget::Replace { id, .. } => id.clone(),
            UploadTarget::Create { parent, name } => {
                path::child_of(parent, name).ok_or(Error::InvalidResponse("file name"))?
            }
        };
        item_from(&self.root, &id, &mut self.ftp)
    }

    fn abort(mut self: Box<Self>) -> Result<()> {
        self.spool = None;
        let _ = self.ftp.rm(self.temp.as_str());
        Ok(())
    }
}

fn item_from(root: &str, id: &ItemId, ftp: &mut RustlsFtpStream) -> Result<Item> {
    let remote = path::remote_path(root, id);
    let argument = (!remote.is_empty()).then_some(remote.as_str());
    if let Ok(line) = ftp.mlst(argument)
        && let Ok(listing) = ListParser::parse_mlst(&line)
    {
        let folder = listing.is_directory();
        let size = u64::try_from(listing.size()).unwrap_or(0);
        let modified = listing.modified();
        let modified = (modified != UNIX_EPOCH).then_some(modified);
        return Ok(Item {
            id: id.clone(),
            parents: vec![path::parent_of(id)],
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
        });
    }
    let size = u64::try_from(ftp.size(remote.as_str()).map_err(ftp_error)?).unwrap_or(0);
    Ok(Item {
        id: id.clone(),
        parents: vec![path::parent_of(id)],
        name: path::name_of(id).to_owned(),
        kind: ItemKind::File,
        size: Some(size),
        modified: None,
        revision: Some(path::revision_of(size, None)),
        hashes: Vec::new(),
        mime: None,
    })
}

/// Check what a person typed for an FTPS account before it is kept: the
/// server offers explicit TLS, its certificate checks out, and it takes that
/// user name and password. Answers words a person can act on; the password
/// never appears in them.
pub fn verify(
    config: &FtpsConfig,
    username: &str,
    password: &str,
) -> std::result::Result<(), String> {
    #[cfg(feature = "test-support")]
    if let Some(tls) = test_trust() {
        return verify_trusting(config, username, password, (*tls).clone());
    }
    probe(FtpsSource::new(
        config.clone(),
        basic_credential(username, password),
    ))
}

/// The certificate authorities a test trusts: the in-process server's own.
/// Compiled out of every other build.
#[cfg(feature = "test-support")]
static TEST_TRUST: std::sync::OnceLock<std::sync::Mutex<Option<Arc<rustls::ClientConfig>>>> =
    std::sync::OnceLock::new();

/// What this process's tests trust in place of the system's authorities.
#[cfg(feature = "test-support")]
pub fn trust_for_tests(tls: rustls::ClientConfig) {
    let slot = TEST_TRUST.get_or_init(|| std::sync::Mutex::new(None));
    if let Ok(mut slot) = slot.lock() {
        *slot = Some(Arc::new(tls));
    }
}

#[cfg(feature = "test-support")]
fn test_trust() -> Option<Arc<rustls::ClientConfig>> {
    TEST_TRUST
        .get()
        .and_then(|slot| slot.lock().ok().and_then(|slot| slot.clone()))
}

/// [`verify`] against `tls`'s own certificate authorities, for a test's
/// in-process server. A mount never creates one.
#[cfg(feature = "test-support")]
pub fn verify_trusting(
    config: &FtpsConfig,
    username: &str,
    password: &str,
    tls: rustls::ClientConfig,
) -> std::result::Result<(), String> {
    probe(FtpsSource::trusting(
        config.clone(),
        basic_credential(username, password),
        tls,
    ))
}

fn basic_credential(username: &str, password: &str) -> Arc<dyn CredentialSource> {
    Arc::new(cloud_source::StaticCredential(Credential::Basic {
        username: username.to_owned(),
        password: zeroize::Zeroizing::new(password.to_owned()),
    }))
}

fn probe(source: Result<FtpsSource>) -> std::result::Result<(), String> {
    let source = source.map_err(|error| error.to_string())?;
    match source.list(&source.root()) {
        Ok(_) => Ok(()),
        Err(error) => Err(sign_in_words(error)),
    }
}

fn sign_in_words(error: Error) -> String {
    match error {
        Error::Unauthorized => "The server rejected that user name and password.".to_owned(),
        Error::Unsupported(detail) => format!("The server does not offer FTPS: {detail}."),
        Error::Offline | Error::Io(_) => "The server could not be reached.".to_owned(),
        Error::NotFound => {
            "The sign-in was accepted, but the server shows no home folder.".to_owned()
        }
        other => format!("The server refused the sign-in: {other}"),
    }
}

fn transport(error: FtpError) -> Error {
    match error {
        FtpError::ConnectionError(io)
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
        FtpError::ConnectionError(io) => Error::Io(io),
        other => ftp_error(other),
    }
}

/// `AUTH TLS` was refused: the server offers plain FTP only, which this
/// account never uses.
fn secure(error: FtpError, credentials: &Arc<dyn CredentialSource>) -> Error {
    match error {
        FtpError::UnexpectedResponse(response)
            if matches!(
                response.status,
                Status::BadCommand
                    | Status::NotImplemented
                    | Status::NotImplementedParameter
                    | Status::BadArguments
            ) =>
        {
            Error::Unsupported(
                "explicit TLS (FTPS); the server offers plain FTP, which this account refuses",
            )
        }
        other => login(other, credentials),
    }
}

fn login(error: FtpError, credentials: &Arc<dyn CredentialSource>) -> Error {
    match &error {
        FtpError::UnexpectedResponse(Response {
            status: Status::NotLoggedIn | Status::InvalidCredentials,
            ..
        }) => {
            credentials.rejected();
            Error::Unauthorized
        }
        FtpError::ConnectionError(_) | FtpError::SecureError(_) => transport(error),
        _ => ftp_error(error),
    }
}

fn ftp_error(error: FtpError) -> Error {
    match error {
        FtpError::ConnectionError(io) => Error::Io(io),
        FtpError::SecureError(_) => Error::InvalidResponse("server certificate"),
        FtpError::UnexpectedResponse(response) => match response.status {
            Status::FileUnavailable | Status::BadFilename => Error::NotFound,
            Status::NotLoggedIn | Status::InvalidCredentials => Error::Unauthorized,
            Status::ExceededStorage => Error::InsufficientStorage,
            Status::NotImplemented | Status::NotImplementedParameter => {
                Error::Unsupported("server operation")
            }
            status => Error::Status(u16::try_from(status.code()).unwrap_or_default()),
        },
        FtpError::BadResponse => Error::InvalidResponse("ftp answer"),
        FtpError::InvalidAddress(_) => Error::Offline,
        FtpError::DataConnectionAlreadyOpen => Error::InvalidResponse("data connection in use"),
    }
}

fn connection_lost(error: &Error) -> bool {
    matches!(error, Error::Offline | Error::Io(_))
}

impl CloudSource for FtpsSource {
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
            // FTP has no resumable store; one transfer carries the file.
            resumable_upload: false,
            upload_chunk: u64::MAX,
            range_reads: true,
            conditional_writes: false,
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
        self.with(|ftp| self.stat_on(ftp, id))
    }

    fn list(&self, folder: &ItemId) -> Result<Vec<Item>> {
        let remote = self.remote(folder);
        let listings = self.with(|ftp| list_on(ftp, &remote))?;
        Ok(listings
            .iter()
            .filter_map(|listing| {
                let id = path::child_of(folder, listing.name())?;
                Some(Self::item_at(&id, listing))
            })
            .collect())
    }

    fn read(
        &self,
        id: &ItemId,
        range: Option<Range<u64>>,
        expect: Option<&Revision>,
    ) -> Result<Download> {
        let mut guard = self
            .connection
            .lock()
            .map_err(|_| Error::InvalidResponse("connection state"))?;
        if guard.is_none() {
            *guard = Some(self.open()?);
        }
        // The body owns its data connection; the control connection is used
        // only to start the transfer, then handed back.
        let ftp = guard
            .as_mut()
            .ok_or(Error::InvalidResponse("connection state"))?;
        let item = self.stat_on(ftp, id)?;
        if let Some(expect) = expect
            && item.revision.as_ref() != Some(expect)
        {
            return Err(Error::Conflict {
                current: item.revision,
            });
        }
        let remote = self.remote(id);
        let total = item.size.unwrap_or(0);
        let range = range.unwrap_or(0..total);
        if range.start > range.end || range.end > total {
            return Err(Error::InvalidResponse("range"));
        }
        if range.start > 0 {
            ftp.resume_transfer(usize::try_from(range.start).unwrap_or(usize::MAX))
                .map_err(ftp_error)?;
        }
        let stream = ftp.retr_as_stream(remote.as_str()).map_err(ftp_error)?;
        // A range that stops before the file's end closes the data connection
        // early, which some servers (libunftp among them) treat as an
        // interrupted transfer and keep its `REST` for the next one. This
        // connection is not used again; the next call dials afresh.
        if range.end < total {
            *guard = None;
        } else {
            drop(guard);
        }
        Ok(Download {
            body: Box::new(FtpsBody {
                stream: Box::new(stream),
                remaining: range.end.saturating_sub(range.start),
            }),
            range,
            total: Some(total),
            revision: item.revision,
        })
    }

    fn begin_upload(&self, target: UploadTarget, _size: u64) -> Result<Box<dyn UploadSession>> {
        let mut ftp = self.open()?;
        let destination = match &target {
            UploadTarget::Replace { id, expect } => {
                self.check_revision(&mut ftp, id, expect.as_ref())?;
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
        let temp = format!(
            "{destination}.tilo-upload-{}",
            uuid::Uuid::new_v4().simple()
        );
        let spool = tempfile::NamedTempFile::new().map_err(Error::Io)?;
        Ok(Box::new(FtpsUpload {
            ftp,
            spool: Some(spool),
            root: self.config.root.clone(),
            target,
            temp,
            offset: 0,
        }))
    }

    fn create_folder(&self, parent: &ItemId, name: &str) -> Result<Item> {
        let id = path::child_of(parent, name).ok_or(Error::InvalidResponse("folder name"))?;
        if self.exists(&id)? {
            return Err(Error::AlreadyExists);
        }
        let remote = self.remote(&id);
        self.with(|ftp| ftp.mkdir(remote.as_str()).map_err(ftp_error))?;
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
        if self.exists(&destination)? {
            return Err(Error::AlreadyExists);
        }
        let (from, to) = (self.remote(id), self.remote(&destination));
        self.with(|ftp| {
            self.check_revision(ftp, id, expect)?;
            ftp.rename(from.as_str(), to.as_str()).map_err(ftp_error)
        })?;
        self.stat(&destination)
    }

    fn delete(&self, id: &ItemId, expect: Option<&Revision>) -> Result<()> {
        self.with(|ftp| {
            let item = self.stat_on(ftp, id)?;
            self.check_revision(ftp, id, expect)?;
            let remote = self.remote(id);
            if item.is_folder() {
                ftp.rmdir(remote.as_str()).map_err(ftp_error)
            } else {
                ftp.rm(remote.as_str()).map_err(ftp_error)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn plain_ftp_is_refused_by_name() {
        assert_eq!(
            config_for_account(
                TYPE_ID,
                &json!({"server_url": "ftp://files.example/", "username": "ada"})
            ),
            Err(AccountError::PlainFtp)
        );
    }

    #[test]
    fn accounts_mount_an_ftps_address_without_secrets() {
        let (config, user) = config_for_account(
            TYPE_ID,
            &json!({"server_url": "ftps://files.example:2121", "username": "ada"}),
        )
        .unwrap();
        assert_eq!(user, "ada");
        assert_eq!(config.port(), 2121);
        for url in [
            "http://files.example/",
            "ftps://ada:pw@files.example/",
            "ftps://files.example/?token=1",
        ] {
            assert_eq!(
                config_for_account(TYPE_ID, &json!({"server_url": url, "username": "ada"})),
                Err(AccountError::InvalidConfiguration),
                "{url}"
            );
        }
        assert_eq!(
            config_for_account("sftp", &json!({})),
            Err(AccountError::NotFiles)
        );
    }
}
