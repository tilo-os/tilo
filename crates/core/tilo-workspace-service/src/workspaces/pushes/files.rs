//! File transfers survive the process that queued them. Only member pushes enter this
//! log, never a server hand-off. An address is due until the host answers. Reopening
//! does not by itself give permission to send anything.

use super::{Going, Workspaces};
use fs_protocol::tree::{self, FILES_APP};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Read as _, Write as _};
use std::path::PathBuf;
use tilo_files::native::private;
use tilo_lock::MutexRecover as _;
use tilo_server_protocol::WorkspaceId;

type Address = [u8; 32];
type Heads = Vec<(String, Vec<automerge::ChangeHash>)>;

/// Each entry is one addition or removal, followed by a checksum covering its
/// scope and the preceding entry. Compact on idle and as removals accumulate.
const ENTRY: usize = 65;
const FORMAT: &[u8; 8] = b"TILOFP\0\x01";
pub(super) const DONE: u8 = 0;
pub(super) const PUSH: u8 = 1;
const HANDED: u8 = 2;
const VERSION: u8 = 3;

type Logs = BTreeMap<WorkspaceId, Option<Log>>;
pub(super) struct Log {
    path: PathBuf,
    scope: Address,
    last: Address,
    entries: usize,
    checked: Option<std::time::Instant>,
    // A version is a manifest still to read. A host answer for its address
    // cannot discharge the obligation to hand over the chunks it names.
    due: BTreeSet<(u8, Address)>,
}

fn invalid() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid pending Files log")
}

impl Log {
    fn new(copies: &Workspaces, id: WorkspaceId, device: Address, host: Address) -> Self {
        let mut binding = blake3::Hasher::new();
        binding.update(b"tilo.files.pending.v1");
        binding.update(id.to_string().as_bytes());
        binding.update(&device);
        binding.update(&host);
        let scope = *binding.finalize().as_bytes();
        Self {
            path: copies.inner.dir.join(format!("{id}.files-pending")),
            scope,
            last: scope,
            entries: 0,
            checked: None,
            due: BTreeSet::new(),
        }
    }

    fn load(&mut self) -> io::Result<()> {
        let mut file = match private::read(&self.path) {
            Ok(file) => io::BufReader::new(file),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(error),
        };
        let mut format = [0; FORMAT.len()];
        file.read_exact(&mut format)?;
        if &format != FORMAT {
            return Err(invalid());
        }
        let mut header = [0; 32];
        file.read_exact(&mut header)?;
        // An empty log is published separately. A torn first addition cannot
        // turn an active log into an apparently successful completion.
        if header == *blake3::hash(&self.scope).as_bytes() {
            return if file.read(&mut [0])? == 0 {
                Ok(())
            } else {
                Err(invalid())
            };
        }
        if header != self.scope {
            return Err(invalid());
        }
        let mut flag = [0];
        while file.read(&mut flag)? != 0 {
            let mut address = [0; 32];
            let mut checksum = [0; 32];
            file.read_exact(&mut address)?;
            file.read_exact(&mut checksum)?;
            let entry = Self::entry(&self.last, flag[0], &address);
            if entry.split_at(33).1 != checksum {
                return Err(invalid());
            }
            if !self.apply(flag[0], address)? {
                return Err(invalid());
            }
            self.last = checksum;
            self.entries = self.entries.saturating_add(1);
        }
        if self.due.is_empty() {
            return Err(invalid());
        }
        Ok(())
    }

    /// A folder has already installed its version when it tells us. If the
    /// ordinary log cannot take it, keep the unanswered notification separately.
    /// This file never supplies work to a sender on its own.
    fn installed(&self) -> io::Result<Self> {
        let scope = blake3::derive_key("tilo.files.pending.installed.v1", &self.scope);
        let mut installed = Self {
            path: self.path.with_extension("files-pending-installed"),
            scope,
            last: scope,
            entries: 0,
            checked: None,
            due: BTreeSet::new(),
        };
        installed.load()?;
        if installed.due.iter().any(|(event, _)| *event != VERSION) {
            return Err(invalid());
        }
        Ok(installed)
    }

    /// The primary log must be verified first. A crash between writes leaves
    /// two copies of the same address, which the primary log deduplicates.
    fn restore_installed(&mut self) -> io::Result<()> {
        let mut installed = self.installed()?;
        let versions: Vec<_> = installed
            .due
            .iter()
            .map(|(_, hash)| hex::encode(hash))
            .collect();
        let hashes: Vec<_> = versions.iter().map(String::as_str).collect();
        self.change(VERSION, &hashes)?;
        installed.change(HANDED, &hashes)
    }

    fn entry(previous: &Address, flag: u8, address: &Address) -> [u8; ENTRY] {
        let mut entry = [0; ENTRY];
        let (body, sum) = entry.split_at_mut(33);
        let (action, bytes) = body.split_at_mut(1);
        action.copy_from_slice(&[flag]);
        bytes.copy_from_slice(address);
        let mut hash = blake3::Hasher::new();
        hash.update(previous);
        hash.update(body);
        sum.copy_from_slice(hash.finalize().as_bytes());
        entry
    }

    fn apply(&mut self, event: u8, address: Address) -> io::Result<bool> {
        match event {
            PUSH | VERSION => Ok(self.due.insert((event, address))),
            DONE => Ok(self.due.remove(&(PUSH, address))),
            HANDED => Ok(self.due.remove(&(VERSION, address))),
            _ => Err(invalid()),
        }
    }

    fn change(&mut self, event: u8, hashes: &[&str]) -> io::Result<()> {
        let mut bytes = Vec::new();
        for hash in hashes {
            let Ok(hash) = blake3::Hash::from_hex(*hash) else {
                continue;
            };
            let address = *hash.as_bytes();
            if self.apply(event, address)? {
                let entry = Self::entry(&self.last, event, &address);
                self.last.copy_from_slice(entry.split_at(33).1);
                bytes.extend_from_slice(&entry);
            }
        }
        if bytes.is_empty() {
            return Ok(());
        }
        if self.entries == 0
            || self.due.is_empty()
            || self.entries > self.due.len().saturating_mul(2).max(256)
        {
            bytes.clear();
            bytes.extend_from_slice(FORMAT);
            if self.due.is_empty() {
                bytes.extend_from_slice(blake3::hash(&self.scope).as_bytes());
            } else {
                bytes.extend_from_slice(&self.scope);
            }
            self.last = self.scope;
            for (event, address) in &self.due {
                let entry = Self::entry(&self.last, *event, address);
                self.last.copy_from_slice(entry.split_at(33).1);
                bytes.extend_from_slice(&entry);
            }
            private::write_atomic(&self.path, &bytes)?;
            self.entries = self.due.len();
        } else {
            let mut file = private::append(&self.path)?;
            file.write_all(&bytes)?;
            file.sync_data()?;
            self.entries = self.entries.saturating_add(bytes.len() / ENTRY);
        }
        Ok(())
    }
}

struct References {
    live: BTreeSet<String>,
    complete: bool,
    /// A version absent from the complete current tree has no blobs to send.
    expanded: BTreeMap<String, Vec<String>>,
}

fn recovered(host: Address) -> Going {
    Going {
        app: FILES_APP.to_owned(),
        host,
        pushed_ms: 0,
        recovered: true,
    }
}

impl Workspaces {
    /// The folder has installed a version. Record its address before the background
    /// reader starts. The folder counts it until handoff or detachment.
    pub(crate) fn queue_version(&self, workspace: &str, hash: &str) {
        drop(self.update_file_log(workspace, Some((VERSION, &[hash])), true));
    }

    /// The namespace has not changed yet. Only a successful reservation may
    /// proceed. There is no installed version to recover on an error.
    pub(crate) fn reserve_version(&self, workspace: &str, hash: &str) -> bool {
        let Some(held) = self.inner.readings.held(workspace) else {
            return false;
        };
        if !held.member {
            return !self.stopped();
        }
        let Some(id) = WorkspaceId::parse(workspace) else {
            return false;
        };
        self.file_log(workspace, Some((VERSION, &[hash])))
            .is_some_and(|logs| matches!(logs.get(&id), Some(Some(_))))
    }

    pub(crate) fn handed_versions(&self, workspace: &str, hashes: &[&str]) {
        drop(self.file_log(workspace, Some((HANDED, hashes))));
    }

    /// A folder stopped with versions waiting for its manifest reader. Take over
    /// their count before the folder releases its own, without waiting on a read.
    pub(crate) fn detach_versions(&self, workspace: &str, versions: impl Iterator<Item = String>) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        let Some(logs) = self.file_log(workspace, None) else {
            return;
        };
        let Some(Some(log)) = logs.get(&id) else {
            return;
        };
        let mut state = self.inner.content.pushes.state.lock_recover();
        let pending = state.versions.entry(workspace.to_owned()).or_default();
        for version in versions {
            if blake3::Hash::from_hex(&version)
                .is_ok_and(|hash| log.due.contains(&(VERSION, *hash.as_bytes())))
            {
                pending.insert(version);
            }
        }
        drop(state);
        drop(logs);
    }

    /// Serialize additions with acknowledgements, without doing disk I/O under the
    /// lock from which folder status is read. A damaged log never means zero due.
    /// Keep the guard through the corresponding change to the in-memory queue.
    pub(super) fn file_log(
        &self,
        workspace: &str,
        change: Option<(u8, &[&str])>,
    ) -> Option<std::sync::MutexGuard<'_, Logs>> {
        self.update_file_log(workspace, change, false)
    }

    fn update_file_log(
        &self,
        workspace: &str,
        change: Option<(u8, &[&str])>,
        installed: bool,
    ) -> Option<std::sync::MutexGuard<'_, Logs>> {
        let id = WorkspaceId::parse(workspace)?;
        let member = self.member_material(id)?;
        let device = member.cert.device_public_key;
        let host = member.hint.host.device_public_key;
        let pushes = &self.inner.content.pushes;
        let mut logs = pushes.files.lock_recover();
        if self.stopped() {
            return None;
        }
        if matches!(change, Some((DONE, _))) && !logs.contains_key(&id) {
            return None;
        }
        let log = logs.entry(id).or_insert_with(|| {
            let mut log = Log::new(self, id, device, host);
            if log.load().and_then(|()| log.restore_installed()).is_err() {
                tracing::error!("could not verify pending Files transfers");
                pushes
                    .state
                    .lock_recover()
                    .unverified
                    .insert(workspace.to_owned());
                return None;
            }
            if !log.due.is_empty() {
                let mut state = pushes.state.lock_recover();
                for (event, hash) in &log.due {
                    if *event == VERSION {
                        state
                            .versions
                            .entry(workspace.to_owned())
                            .or_default()
                            .insert(hex::encode(hash));
                    } else {
                        state
                            .going
                            .entry(workspace.to_owned())
                            .or_default()
                            .insert(hex::encode(hash), recovered(host));
                    }
                }
                drop(state);
            }
            Some(log)
        });
        if let Some(active) = log.as_mut()
            && (active.scope != Log::new(self, id, device, host).scope
                || change.is_some_and(|(event, hashes)| active.change(event, hashes).is_err()))
        {
            tracing::error!("could not update pending Files transfers");
            pushes
                .state
                .lock_recover()
                .unverified
                .insert(workspace.to_owned());
            *log = None;
        }
        if installed
            && log.is_none()
            && let Some((VERSION, hashes)) = change
            && Log::new(self, id, device, host)
                .installed()
                .and_then(|mut installed| installed.change(VERSION, hashes))
                .is_err()
        {
            tracing::error!("could not retain an installed Files version on this device");
        }
        Some(logs)
    }

    /// Read only the workspace's current records. An incomplete tree, missing source or
    /// unresolved membership is not evidence that a pending file has been deleted.
    async fn current_files(&self, workspace: &str, heads: &mut Heads) -> Option<BTreeSet<String>> {
        let mut read = async |record: String| {
            let saved = self
                .resource_document(workspace, FILES_APP, &record)
                .await
                .ok()??;
            let mut document = automerge::AutoCommit::load(&saved).ok()?;
            heads.push((record, document.get_heads()));
            Some(document)
        };
        let mut chunks = fs_protocol::TreeChunks::default();
        let index = read(tree::document_id()).await?;
        chunks.read_index(&index);
        for chunk in chunks.listed() {
            let record = tree::chunk_record(&index, chunk);
            chunks.read_chunk(chunk, &read(record).await?);
        }
        let tree = chunks.tree();
        // live_files also lists directories. Only files with content have addresses.
        tree::live_files(&tree)
            .iter()
            .filter(|file| {
                file.node.kind == fs_protocol::FileNodeKind::File
                    && (file.node.size != 0 || file.node.hash.is_some())
            })
            .map(|file| {
                let hash = file.node.hash.as_ref()?;
                blake3::Hash::from_hex(hash)
                    .ok()
                    .map(|value| value.to_hex().to_string())
            })
            .collect()
    }

    /// Check the very records that justified the transfer, including the index
    /// that placed them. An unchanged record needs no second tree walk.
    async fn still_current(&self, workspace: &str, records: Heads) -> bool {
        use crate::workspaces::{KeptDocument, RecordRead};
        for (record, before) in records {
            let Ok(RecordRead::Kept(Some(current))) = self
                .resource_document_after(workspace, FILES_APP, &record, &before)
                .await
            else {
                return false;
            };
            let after = match current {
                KeptDocument::After { heads, .. } => heads,
                KeptDocument::Whole(bytes) => {
                    let Ok(mut doc) = automerge::AutoCommit::load(&bytes) else {
                        return false;
                    };
                    doc.get_heads()
                }
            };
            if before != after {
                return false;
            }
        }
        true
    }

    /// Unavailable records have no outgoing push to start the ordinary retry
    /// clock. Give them the same patience. A new link still gets a fresh look.
    fn check_due(&self, workspace: &str, id: WorkspaceId, all: bool) -> bool {
        let Some(mut logs) = self.file_log(workspace, None) else {
            return false;
        };
        let Some(Some(log)) = logs.get_mut(&id) else {
            return false;
        };
        let patience = std::time::Duration::from_millis(super::PUSH_PATIENCE_MS);
        if !all && log.checked.is_some_and(|when| when.elapsed() < patience) {
            return false;
        }
        log.checked = Some(tilo_clock::now());
        drop(logs);
        true
    }

    /// Read the references off the runtime workers. For a version the folder had
    /// not handed over, include its entire manifest. For an ordinary retry, retain
    /// just those chunks which still need an answer.
    fn referenced(
        &self,
        workspace: &str,
        roots: BTreeSet<String>,
        mut wanted: BTreeSet<String>,
        versions: &BTreeSet<String>,
    ) -> Option<References> {
        let mut refs = References {
            live: BTreeSet::new(),
            complete: true,
            expanded: BTreeMap::new(),
        };
        for gone in versions.difference(&roots) {
            refs.expanded.insert(gone.clone(), Vec::new());
        }
        let (due, rest): (Vec<_>, Vec<_>) = roots
            .into_iter()
            .partition(|root| wanted.contains(root) || versions.contains(root));
        for hash in due.into_iter().chain(rest) {
            if self.stopped() {
                return None;
            }
            if wanted.is_empty() && refs.expanded.len() == versions.len() {
                break;
            }
            let Some(bytes) = self.kept_record_bytes(workspace, FILES_APP, &hash) else {
                refs.complete = false;
                continue;
            };
            let mut expand = versions.contains(&hash).then(|| vec![hash.clone()]);
            if tilo_fs::content::begins_manifest(&bytes) {
                let Ok(manifest) = tilo_fs::content::Manifest::decode(&bytes) else {
                    refs.complete = false;
                    continue;
                };
                for part in manifest.chunks() {
                    let chunk = hex::encode(part.hash);
                    if let Some(content) = expand.as_mut() {
                        content.push(chunk.clone());
                    }
                    if wanted.remove(&chunk) {
                        refs.live.insert(chunk);
                    }
                }
            }
            if let Some(content) = expand {
                refs.expanded.insert(hash.clone(), content);
            }
            if wanted.remove(&hash) {
                refs.live.insert(hash);
            }
        }
        Some(refs)
    }

    /// The host's acknowledgement is the only success. Do not manufacture a new
    /// record on recovery or offer arbitrary content mentioned by a remote record.
    pub(super) async fn resume_files(&self, workspace: &str, all: bool) {
        let Some(id) = WorkspaceId::parse(workspace) else {
            return;
        };
        let now = tilo_clock::unix_now_ms();
        let (mut pending, versions) = {
            let state = self.inner.content.pushes.state.lock_recover();
            let due: BTreeMap<_, _> = state
                .going
                .get(workspace)
                .into_iter()
                .flatten()
                .filter(|(_, transfer)| {
                    transfer.recovered
                        && (all
                            || now.saturating_sub(transfer.pushed_ms) >= super::PUSH_PATIENCE_MS)
                })
                .map(|(hash, transfer)| (hash.clone(), transfer.host))
                .collect();
            let versions = state.versions.get(workspace).cloned().unwrap_or_default();
            drop(state);
            (due, versions)
        };
        if (pending.is_empty() && versions.is_empty()) || !self.member_settled(id) || self.stopped()
        {
            return;
        }
        let Some(member) = self.member_material(id) else {
            return;
        };
        let host = member.hint.host.device_public_key;
        let device = member.cert.device_public_key;
        if !self.may_push_content(workspace, device, FILES_APP).await
            || !self.check_due(workspace, id, all)
        {
            return;
        }
        let mut records = Heads::new();
        let Some(roots) = self.current_files(workspace, &mut records).await else {
            return;
        };
        let wanted = pending.keys().cloned().collect();
        let copies = self.clone();
        let name = workspace.to_owned();
        let Ok(Some(mut refs)) =
            tokio::task::spawn_blocking(move || copies.referenced(&name, roots, wanted, &versions))
                .await
        else {
            return;
        };
        if !self.still_current(workspace, records).await
            || self.stopped()
            || !self.member_settled(id)
            || !self.may_push_content(workspace, device, FILES_APP).await
            || !self.member_material(id).is_some_and(|m| {
                m.cert.device_public_key == device && m.hint.host.device_public_key == host
            })
        {
            return;
        }
        // Persisting a handoff can block. Recheck authority at dispatch as well.
        if let Some(send) = self.resume_current(id, workspace, &mut pending, &mut refs, host)
            && !send.is_empty()
            && self.may_push_content(workspace, device, FILES_APP).await
            && !self.stopped()
            && self.member_settled(id)
            && self.member_link(id).is_some()
            && self.transfers_verified(workspace)
            && self.member_material(id).is_some_and(|member| {
                member.cert.device_public_key == device
                    && member.hint.host.device_public_key == host
            })
        {
            self.send_push(id, host, send);
        }
    }

    /// A crash between the two writes leaves both obligations. The older one
    /// may go away only after every new address has been recorded.
    fn expand_versions(
        &self,
        workspace: &str,
        log: &mut Log,
        host: Address,
        pending: &mut BTreeMap<String, Address>,
        refs: &mut References,
    ) -> io::Result<()> {
        if refs.expanded.is_empty() {
            return Ok(());
        }
        {
            let state = self.inner.content.pushes.state.lock_recover();
            let Some(waiting) = state.versions.get(workspace) else {
                return Ok(());
            };
            refs.expanded.retain(|hash, _| waiting.contains(hash));
            drop(state);
        }
        let content: Vec<_> = refs
            .expanded
            .values()
            .flatten()
            .map(String::as_str)
            .collect();
        let handed: Vec<_> = refs.expanded.keys().map(String::as_str).collect();
        log.change(PUSH, &content)?;
        log.change(HANDED, &handed)?;
        let mut state = self.inner.content.pushes.state.lock_recover();
        if let Some(waiting) = state.versions.get_mut(workspace) {
            for hash in handed {
                waiting.remove(hash);
            }
        }
        let going = state.going.entry(workspace.to_owned()).or_default();
        for hash in content {
            going
                .entry(hash.to_owned())
                .or_insert_with(|| recovered(host));
            pending.insert(hash.to_owned(), host);
            refs.live.insert(hash.to_owned());
        }
        drop(state);
        self.going_moved(workspace);
        Ok(())
    }

    fn resume_current(
        &self,
        id: WorkspaceId,
        workspace: &str,
        pending: &mut BTreeMap<String, Address>,
        refs: &mut References,
        host: Address,
    ) -> Option<Vec<(String, String)>> {
        let now = tilo_clock::unix_now_ms();
        let mut logs = self.file_log(workspace, None)?;
        let active = logs.get_mut(&id)?.as_mut()?;
        if self
            .expand_versions(workspace, active, host, pending, refs)
            .is_err()
        {
            tracing::error!("could not record the content of a pending Files version");
            self.inner
                .content
                .pushes
                .state
                .lock_recover()
                .unverified
                .insert(workspace.to_owned());
            logs.insert(id, None);
            return None;
        }
        let mut send = Vec::new();
        let mut gone = Vec::new();
        {
            let mut state = self.inner.content.pushes.state.lock_recover();
            let going = state.going.get_mut(workspace)?;
            for (hash, target) in pending.iter() {
                let Some(g) = going.get_mut(hash) else {
                    continue;
                };
                if target != &host || !g.recovered || g.host != host {
                    continue;
                }
                if refs.live.remove(hash) {
                    g.pushed_ms = now;
                    send.push((FILES_APP.to_owned(), hash.clone()));
                } else if refs.complete {
                    gone.push(hash.as_str());
                }
            }
            drop(state);
        }
        if !gone.is_empty() {
            // Cancellation is not an acknowledgement. A fresh write of the same address
            // cannot interleave between the check above and retiring this older transfer.
            if active.change(DONE, &gone).is_err() {
                tracing::error!("could not cancel obsolete Files transfers");
                self.inner
                    .content
                    .pushes
                    .state
                    .lock_recover()
                    .unverified
                    .insert(workspace.to_owned());
                logs.insert(id, None);
                return None;
            }
            let mut state = self.inner.content.pushes.state.lock_recover();
            if let Some(going) = state.going.get_mut(workspace) {
                for hash in gone {
                    if going.get(hash).is_some_and(|it| it.recovered) {
                        going.remove(hash);
                    }
                }
            }
            drop(state);
            self.going_moved(workspace);
        }
        drop(logs);
        Some(send)
    }
}
