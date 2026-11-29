//! SMB shares as a [`cloud_source::CloudSource`], Windows shares and Samba
//! alike.
//!
//! - **One share per account.** Settings names the server, the share and
//!   optionally a folder inside it; the account's root is that folder.
//! - **A password account or a guest.** A share that allows guests mounts
//!   without a sign-in; any other asks for its user and password, and a share
//!   that is not there says so.
//! - **Reads are ranged** and pipelined by the client, and an upload writes
//!   chunks at its offset into a temporary name that is renamed into place
//!   when the last byte arrived, so a restart continues from what the server
//!   holds ([`cloud_source::UploadSession::state`]).
//! - **Changes are polled.** SMB has a change-notify, but a share that has
//!   been idle longer than a mount's lifetime is not something to hold open;
//!   the size and times are the revision.

#![allow(
    clippy::missing_errors_doc,
    reason = "every fallible method returns the provider-neutral cloud_source::Error documented on the type"
)]

use std::io::Read;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use cloud_source::{
    Capabilities, ChangeFeed, CloudSource, Credential, CredentialSource, Download, Error, Item,
    ItemId, ItemKind, Notify, Result, Revision, Support, UploadSession, UploadState, UploadTarget,
    path,
};
use serde::{Deserialize, Serialize};
use smb2::{ClientConfig, ErrorKind, FileWriter, SmbClient, Tree, pack::FileTime};
use url::Url;

pub const TYPE_ID: &str = "smb";
pub const DEFAULT_PORT: u16 = 445;
pub const DEFAULT_UPLOAD_CHUNK: u64 = 4 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SmbConfig {
    /// `smb://host[:port]`: the server. The share is named separately.
    pub server: Url,
    pub share: String,
    /// The folder inside the share the account mounts; empty for the share's
    /// own root.
    #[serde(default)]
    pub root: String,
    /// A guest share: no password is used and none is asked for.
    #[serde(default)]
    pub guest: bool,
    pub upload_chunk: u64,
}

impl SmbConfig {
    pub fn new(server: Url, share: &str) -> Self {
        Self {
            server,
            share: share.to_owned(),
            root: String::new(),
            guest: false,
            upload_chunk: DEFAULT_UPLOAD_CHUNK,
        }
    }

    fn address(&self) -> String {
        let host = self.server.host_str().unwrap_or_default();
        format!("{host}:{}", self.server.port().unwrap_or(DEFAULT_PORT))
    }
}

/// Why an account cannot be mounted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AccountError {
    NotFiles,
    /// No server, no share, an address that is not `smb://`, one carrying a
    /// login or query, or no user name for a share that is not a guest.
    InvalidConfiguration,
}

pub fn config_for_account(
    type_id: &str,
    config: &serde_json::Value,
) -> std::result::Result<(SmbConfig, String), AccountError> {
    if type_id != TYPE_ID {
        return Err(AccountError::NotFiles);
    }
    let text = |key: &str| config.get(key).and_then(serde_json::Value::as_str);
    let url = Url::parse(text("server_url").ok_or(AccountError::InvalidConfiguration)?)
        .map_err(|_| AccountError::InvalidConfiguration)?;
    if url.scheme() != "smb"
        || url.host_str().is_none_or(str::is_empty)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AccountError::InvalidConfiguration);
    }
    let share = text("share").unwrap_or_default().trim().to_owned();
    if share.is_empty() || share.contains(['/', '\\']) || share.len() > 80 {
        return Err(AccountError::InvalidConfiguration);
    }
    let guest = config
        .get("guest")
        .and_then(serde_json::Value::as_bool)
        .unwrap_or(false);
    let username = text("username").unwrap_or_default().to_owned();
    if !guest && (username.is_empty() || username.len() > 256) {
        return Err(AccountError::InvalidConfiguration);
    }
    let mut mount = SmbConfig::new(url, &share);
    mount.guest = guest;
    text("root")
        .unwrap_or_default()
        .trim_end_matches('/')
        .clone_into(&mut mount.root);
    Ok((mount, username))
}

struct Connection {
    client: SmbClient,
    tree: Tree,
}

/// A mounted SMB share. The client and its tree are shared across calls; a
/// session the server ended is dialled again once.
pub struct SmbSource {
    config: SmbConfig,
    credentials: Arc<dyn CredentialSource>,
    runtime: Arc<tokio::runtime::Runtime>,
    connection: Mutex<Option<Connection>>,
}

impl SmbSource {
    pub fn new(config: SmbConfig, credentials: Arc<dyn CredentialSource>) -> Result<Self> {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .thread_name("tilo-smb")
            .build()
            .map_err(|_| Error::InvalidResponse("client build"))?;
        Ok(Self {
            config,
            credentials,
            runtime: Arc::new(runtime),
            connection: Mutex::new(None),
        })
    }

    pub fn config(&self) -> &SmbConfig {
        &self.config
    }

    fn block_on<F: std::future::Future>(&self, future: F) -> F::Output {
        self.runtime.block_on(future)
    }

    fn sign_in(&self) -> Result<(String, String)> {
        if self.config.guest {
            return Ok(("Guest".to_owned(), String::new()));
        }
        match self.credentials.credential()? {
            Credential::Basic { username, password } => {
                Ok((username, password.as_str().to_owned()))
            }
            _ => Err(Error::Unsupported("session credentials")),
        }
    }

    async fn connect(&self) -> Result<Connection> {
        let (username, password) = self.sign_in()?;
        let mut client = SmbClient::connect(ClientConfig {
            addr: self.config.address(),
            username,
            password,
            domain: String::new(),
            auto_reconnect: true,
            ..ClientConfig::default()
        })
        .await
        .map_err(|error| self.failure(error))?;
        let tree = client
            .connect_share(&self.config.share)
            .await
            .map_err(|error| self.failure(error))?;
        Ok(Connection { client, tree })
    }

    fn failure(&self, error: smb2::Error) -> Error {
        if matches!(
            error.kind(),
            ErrorKind::AuthRequired | ErrorKind::SigningRequired
        ) && !self.config.guest
        {
            self.credentials.rejected();
        }
        answer(error)
    }

    fn remote(&self, id: &ItemId) -> String {
        path::remote_path(&self.config.root, id)
    }

    /// Run `request` on the connection, dialling and signing in again once
    /// when the server had ended the session.
    fn with<T>(&self, mut request: impl FnMut(&mut Connection) -> Result<T>) -> Result<T> {
        for attempt in 0..2 {
            let mut guard = self
                .connection
                .lock()
                .map_err(|_| Error::InvalidResponse("connection state"))?;
            if guard.is_none() {
                *guard = Some(self.block_on(self.connect())?);
            }
            let Some(connection) = guard.as_mut() else {
                return Err(Error::InvalidResponse("connection state"));
            };
            match request(connection) {
                Err(Error::Offline) if attempt == 0 => *guard = None,
                result => return result,
            }
        }
        Err(Error::Offline)
    }

    fn item_at(id: &ItemId, size: u64, folder: bool, modified: FileTime) -> Item {
        let modified = modified.to_system_time();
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

    fn stat_on(&self, connection: &mut Connection, id: &ItemId) -> Result<Item> {
        let remote = self.remote(id);
        let info = self
            .block_on(connection.client.stat(&mut connection.tree, &remote))
            .map_err(|error| self.failure(error))?;
        Ok(Self::item_at(
            id,
            info.size,
            info.is_directory,
            info.modified,
        ))
    }

    fn check_revision(
        &self,
        connection: &mut Connection,
        id: &ItemId,
        expect: Option<&Revision>,
    ) -> Result<()> {
        let Some(expect) = expect else {
            return Ok(());
        };
        let current = self.stat_on(connection, id)?;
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

/// Check what a person typed for a share before it is kept: the share is
/// there and takes that user name and password, or its guests. Answers words a
/// person can act on; the password never appears in them.
pub fn verify(
    config: &SmbConfig,
    username: &str,
    password: &str,
) -> std::result::Result<(), String> {
    let credentials = Arc::new(cloud_source::StaticCredential(Credential::Basic {
        username: username.to_owned(),
        password: zeroize::Zeroizing::new(password.to_owned()),
    }));
    let source = SmbSource::new(config.clone(), credentials).map_err(|error| error.to_string())?;
    match source.list(&source.root()) {
        Ok(_) => Ok(()),
        Err(error) => Err(sign_in_words(error)),
    }
}

fn sign_in_words(error: Error) -> String {
    match error {
        Error::NotFound => "The share was not found.".to_owned(),
        Error::Unauthorized => "The share rejected that user name and password.".to_owned(),
        Error::Forbidden => "That account may not open the share.".to_owned(),
        Error::Offline | Error::Io(_) => "The server could not be reached.".to_owned(),
        other => format!("The server refused the share: {other}"),
    }
}

/// The provider error an SMB failure is, without the account's own policy
/// (whether a rejected sign-in is worth reporting).
#[allow(
    clippy::needless_pass_by_value,
    reason = "every call site maps an error by value"
)]
fn answer(error: smb2::Error) -> Error {
    match error.kind() {
        ErrorKind::AuthRequired | ErrorKind::SigningRequired => Error::Unauthorized,
        ErrorKind::AccessDenied | ErrorKind::SharingViolation => Error::Forbidden,
        ErrorKind::NotFound => Error::NotFound,
        ErrorKind::AlreadyExists => Error::AlreadyExists,
        ErrorKind::DiskFull => Error::InsufficientStorage,
        ErrorKind::ConnectionLost
        | ErrorKind::TimedOut
        | ErrorKind::SessionExpired
        | ErrorKind::Cancelled => Error::Offline,
        ErrorKind::Unsupported => Error::Unsupported("server operation"),
        ErrorKind::InvalidName => Error::InvalidResponse("a name this share refuses"),
        _ => Error::InvalidResponse("smb answer"),
    }
}

/// A file body read at an offset, driven from the caller's thread.
struct SmbBody {
    runtime: Arc<tokio::runtime::Runtime>,
    reader: smb2::FileReader,
    offset: u64,
    remaining: u64,
}

impl Read for SmbBody {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        if self.remaining == 0 {
            return Ok(0);
        }
        let want = self
            .remaining
            .min(u64::try_from(out.len()).unwrap_or(u64::MAX));
        let bytes = self
            .runtime
            .block_on(self.reader.read_at(self.offset, want))
            .map_err(std::io::Error::other)?;
        if bytes.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "body cut short",
            ));
        }
        let count = bytes.len().min(out.len());
        let Some(target) = out.get_mut(..count) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "read buffer",
            ));
        };
        let Some(source) = bytes.get(..count) else {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "read answer",
            ));
        };
        target.copy_from_slice(source);
        self.offset = self
            .offset
            .saturating_add(u64::try_from(count).unwrap_or(u64::MAX));
        self.remaining = self
            .remaining
            .saturating_sub(u64::try_from(count).unwrap_or(u64::MAX));
        Ok(count)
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
struct SmbUpload {
    runtime: Arc<tokio::runtime::Runtime>,
    client: SmbClient,
    tree: Tree,
    writer: Option<FileWriter>,
    root: String,
    target: UploadTarget,
    temp: String,
    offset: u64,
}

impl UploadSession for SmbUpload {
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
        let Some(writer) = self.writer.as_mut() else {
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
            .block_on(writer.write_chunk(&buffer))
            .map_err(answer)?;
        self.offset = self.offset.saturating_add(len);
        Ok(())
    }

    fn finish(mut self: Box<Self>) -> Result<Item> {
        let runtime = Arc::clone(&self.runtime);
        let writer = self.writer.take().ok_or(Error::SessionExpired)?;
        runtime.block_on(writer.finish()).map_err(answer)?;
        let destination = match &self.target {
            UploadTarget::Replace { id, .. } => path::remote_path(&self.root, id),
            UploadTarget::Create { parent, name } => path::child_of(parent, name)
                .map(|id| path::remote_path(&self.root, &id))
                .ok_or(Error::InvalidResponse("file name"))?,
        };
        if matches!(&self.target, UploadTarget::Replace { .. }) {
            let _ = runtime.block_on(self.client.delete_file(&self.tree, &destination));
        }
        runtime
            .block_on(self.client.rename(&self.tree, &self.temp, &destination))
            .map_err(answer)?;
        let id = match &self.target {
            UploadTarget::Replace { id, .. } => id.clone(),
            UploadTarget::Create { parent, name } => {
                path::child_of(parent, name).ok_or(Error::InvalidResponse("file name"))?
            }
        };
        let info = runtime
            .block_on(self.client.stat(&mut self.tree, &destination))
            .map_err(answer)?;
        let modified = info.modified.to_system_time();
        Ok(Item {
            id: id.clone(),
            parents: vec![path::parent_of(&id)],
            name: path::name_of(&id).to_owned(),
            kind: ItemKind::File,
            size: Some(info.size),
            modified,
            revision: Some(path::revision_of(info.size, modified)),
            hashes: Vec::new(),
            mime: None,
        })
    }

    fn abort(mut self: Box<Self>) -> Result<()> {
        let runtime = Arc::clone(&self.runtime);
        if let Some(writer) = self.writer.take() {
            let _ = runtime.block_on(writer.abort());
        }
        let _ = runtime.block_on(self.client.delete_file(&self.tree, &self.temp));
        Ok(())
    }
}

impl CloudSource for SmbSource {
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
            multiple_parents: false,
            duplicate_names: false,
            // A Windows share, and a Samba one by default, compares names
            // without case.
            case_insensitive: true,
            native_documents: false,
        }
    }

    fn root(&self) -> ItemId {
        ItemId::new("")
    }

    fn stat(&self, id: &ItemId) -> Result<Item> {
        self.with(|connection| self.stat_on(connection, id))
    }

    fn list(&self, folder: &ItemId) -> Result<Vec<Item>> {
        let remote = self.remote(folder);
        let entries = self.with(|connection| {
            self.block_on(
                connection
                    .client
                    .list_directory(&mut connection.tree, &remote),
            )
            .map_err(|error| self.failure(error))
        })?;
        Ok(entries
            .iter()
            .filter_map(|entry| {
                let id = path::child_of(folder, &entry.name)?;
                Some(Self::item_at(
                    &id,
                    entry.size,
                    entry.is_directory,
                    entry.modified,
                ))
            })
            .collect())
    }

    fn read(
        &self,
        id: &ItemId,
        range: Option<Range<u64>>,
        expect: Option<&Revision>,
    ) -> Result<Download> {
        let remote = self.remote(id);
        let (reader, item) = self.with(|connection| {
            let item = self.stat_on(connection, id)?;
            if let Some(expect) = expect
                && item.revision.as_ref() != Some(expect)
            {
                return Err(Error::Conflict {
                    current: item.revision,
                });
            }
            let reader = self
                .block_on(
                    connection
                        .client
                        .open_file_reader(&connection.tree, &remote),
                )
                .map_err(|error| self.failure(error))?;
            Ok((reader, item))
        })?;
        let total = item.size.unwrap_or(0);
        let range = range.unwrap_or(0..total);
        if range.start > range.end || range.end > total {
            return Err(Error::InvalidResponse("range"));
        }
        Ok(Download {
            revision: item.revision,
            body: Box::new(SmbBody {
                runtime: Arc::clone(&self.runtime),
                reader,
                offset: range.start,
                remaining: range.end.saturating_sub(range.start),
            }),
            range,
            total: Some(total),
        })
    }

    fn begin_upload(&self, target: UploadTarget, _size: u64) -> Result<Box<dyn UploadSession>> {
        let (client, tree) = {
            let connection = self.block_on(self.connect())?;
            (connection.client, connection.tree)
        };
        let (mut client, mut tree) = (client, tree);
        let destination = match &target {
            UploadTarget::Replace { id, expect } => {
                let remote = path::remote_path(&self.config.root, id);
                if let Some(expect) = expect {
                    let info = self
                        .block_on(client.stat(&mut tree, &remote))
                        .map_err(|error| self.failure(error))?;
                    let modified = info.modified.to_system_time();
                    let current = path::revision_of(info.size, modified);
                    if &current != expect {
                        return Err(Error::Conflict {
                            current: Some(current),
                        });
                    }
                }
                remote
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
        let writer = self
            .block_on(client.create_file_writer(&tree, &temp))
            .map_err(|error| self.failure(error))?;
        Ok(Box::new(SmbUpload {
            runtime: Arc::clone(&self.runtime),
            client,
            tree,
            writer: Some(writer),
            root: self.config.root.clone(),
            target,
            temp,
            offset: 0,
        }))
    }

    fn resume_upload(&self, state: &UploadState) -> Result<Box<dyn UploadSession>> {
        let state: ResumeState =
            serde_json::from_str(&state.0).map_err(|_| Error::SessionExpired)?;
        let connection = self.block_on(self.connect())?;
        let (mut client, mut tree) = (connection.client, connection.tree);
        let info = self
            .block_on(client.stat(&mut tree, &state.temp))
            .map_err(|_| Error::SessionExpired)?;
        if info.size < state.offset {
            return Err(Error::SessionExpired);
        }
        let writer = self
            .block_on(client.create_file_writer_at(&tree, &state.temp, state.offset))
            .map_err(|_| Error::SessionExpired)?;
        Ok(Box::new(SmbUpload {
            runtime: Arc::clone(&self.runtime),
            client,
            tree,
            writer: Some(writer),
            root: self.config.root.clone(),
            target: state.target,
            temp: state.temp,
            offset: state.offset,
        }))
    }

    fn create_folder(&self, parent: &ItemId, name: &str) -> Result<Item> {
        let id = path::child_of(parent, name).ok_or(Error::InvalidResponse("folder name"))?;
        if self.exists(&id)? {
            return Err(Error::AlreadyExists);
        }
        let remote = self.remote(&id);
        self.with(|connection| {
            self.block_on(
                connection
                    .client
                    .create_directory(&connection.tree, &remote),
            )
            .map_err(|error| self.failure(error))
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
        if self.exists(&destination)? {
            return Err(Error::AlreadyExists);
        }
        let (from, to) = (self.remote(id), self.remote(&destination));
        self.with(|connection| {
            self.check_revision(connection, id, expect)?;
            self.block_on(connection.client.rename(&connection.tree, &from, &to))
                .map_err(|error| self.failure(error))
        })?;
        self.stat(&destination)
    }

    fn delete(&self, id: &ItemId, expect: Option<&Revision>) -> Result<()> {
        let remote = self.remote(id);
        self.with(|connection| {
            let item = self.stat_on(connection, id)?;
            self.check_revision(connection, id, expect)?;
            if item.is_folder() {
                self.block_on(
                    connection
                        .client
                        .delete_directory(&connection.tree, &remote),
                )
            } else {
                self.block_on(connection.client.delete_file(&connection.tree, &remote))
            }
            .map_err(|error| self.failure(error))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn accounts_mount_a_share_by_name() {
        let (config, user) = config_for_account(
            TYPE_ID,
            &json!({"server_url": "smb://files.example", "share": "docs", "username": "ada"}),
        )
        .unwrap();
        assert_eq!(user, "ada");
        assert_eq!(config.share, "docs");
        assert_eq!(config.address(), "files.example:445");
    }

    #[test]
    fn a_guest_share_asks_for_no_user() {
        let (config, user) = config_for_account(
            TYPE_ID,
            &json!({"server_url": "smb://files.example", "share": "public", "guest": true}),
        )
        .unwrap();
        assert!(config.guest);
        assert!(user.is_empty());
        assert_eq!(
            config_for_account(
                TYPE_ID,
                &json!({"server_url": "smb://files.example", "share": "public"})
            ),
            Err(AccountError::InvalidConfiguration)
        );
    }

    #[test]
    fn an_address_is_a_server_and_a_share_alone() {
        for config in [
            json!({"server_url": "http://files.example", "share": "docs", "username": "a"}),
            json!({"server_url": "smb://a:pw@files.example", "share": "docs", "username": "a"}),
            json!({"server_url": "smb://files.example", "share": "a/b", "username": "a"}),
            json!({"server_url": "smb://files.example", "share": "", "username": "a"}),
        ] {
            assert_eq!(
                config_for_account(TYPE_ID, &config),
                Err(AccountError::InvalidConfiguration),
                "{config}"
            );
        }
        assert_eq!(
            config_for_account("ftps", &json!({})),
            Err(AccountError::NotFiles)
        );
    }
}
