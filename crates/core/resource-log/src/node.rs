//! A device: the logs it keeps, the workspace's directories, and what it sends and takes.
//! A server is a device that also orders logs, keeps every entry, and answers others.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use crate::action::{ApplyError, Apps};
use crate::batch::{Batch, EpochCertificate, Head, sign_state, state_signed};
use crate::blobs::{self, BlobError, BlobStore, boundaries, from_boundaries};
use crate::entry::{Body, Entry, Sealer};
use crate::id::{
    DeviceKey, Hash, LogId, MemberId, Position, ResourceId, Signature, Signer, WorkspaceId,
};
use crate::log::{Covers, Env, Invocation, Keeps, Log, LogError, Outcome};
use crate::state::Resource;
use crate::store::Store;
use crate::sync::{Message, Want, resources_hash};
use crate::value::BlobRef;
use crate::workspace::{Directories, Directory};
use bao_tree::{ChunkNum, ChunkRanges};

/// Splits ranges into pieces of at most `BLOB_PIECE` chunks.
fn pieces(ranges: &ChunkRanges) -> Vec<ChunkRanges> {
    let mut out = Vec::new();
    for pair in ranges.boundaries().chunks(2) {
        let (start, end) = match pair {
            [s, e] => (s.0, e.0),
            [s] => (s.0, u64::MAX),
            _ => continue,
        };
        let mut at = start;
        while at < end {
            let next = at.saturating_add(BLOB_PIECE).min(end);
            out.push(ChunkRanges::from(ChunkNum(at)..ChunkNum(next)));
            at = next;
        }
    }
    out
}

/// A blob travels in pieces of this many 1 KiB chunks (4 MiB), each its own message,
/// so a large file streams and a lost piece costs one piece.
const BLOB_PIECE: u64 = 4096;

/// Below this many entries a follower catching up gets the entries; above, the resources
/// that changed.
const TAIL: u64 = 1024;

/// Who a device is and the code it runs.
#[derive(Clone)]
pub struct Identity {
    pub signer: Arc<Signer>,
    pub member: MemberId,
    pub workspace: WorkspaceId,
    pub workspace_log: LogId,
    pub apps: Arc<dyn Apps>,
    pub sealer: Arc<dyn Sealer>,
}

impl Identity {
    pub fn key(&self) -> DeviceKey {
        self.signer.device()
    }

    fn env(&self) -> Env<'_> {
        Env {
            workspace: self.workspace,
            apps: self.apps.as_ref(),
            sealer: self.sealer.as_ref(),
        }
    }
}

/// What a device counts, for tests and measurements.
#[derive(Clone, Copy, Debug, Default)]
pub struct Counters {
    pub entries_applied: u64,
    pub entries_skipped: u64,
    pub resources_received: u64,
    pub blob_bytes_received: u64,
}

/// The engine every device runs.
pub struct Node {
    pub me: Identity,
    logs: HashMap<LogId, Log>,
    directories: Directories,
    outbox: Vec<(DeviceKey, Message)>,
    /// Servers to ask before the workspace log names them.
    bootstrap: Vec<DeviceKey>,
    /// Batches waiting for the workspace log to reach their grants stamp.
    waiting: Vec<(DeviceKey, Message)>,
    /// Where a log's entries go when the placement is not right yet.
    origins: HashMap<LogId, DeviceKey>,
    /// Entries of this device's that were refused, with why.
    pub refused: Vec<(LogId, Hash, String)>,
    /// Batches this device could not apply and did not ask again for: a sender that is
    /// wrong, not a gap.
    pub rejected: Vec<(LogId, DeviceKey, String)>,
    pub history: HashMap<LogId, Vec<(Batch, Vec<Entry>)>>,
    feed_cursor: BTreeMap<DeviceKey, u64>,
    pub counters: Counters,
    pub server: Option<ServerPart>,
    /// The blobs this device keeps, when it keeps any.
    pub blobs: Option<BlobStore>,
    /// The blobs being fetched, and from whom.
    blob_sources: HashMap<Hash, Fetching>,
}

/// A blob being fetched: the devices that may have it, best first, and which of them a
/// retry asks.
struct Fetching {
    blob: BlobRef,
    sources: Vec<DeviceKey>,
    asked: usize,
}

/// What a server keeps beyond a device.
pub struct ServerPart {
    store: Box<dyn Store>,
    followers: HashMap<LogId, BTreeMap<DeviceKey, Keeps>>,
    certs: HashMap<LogId, EpochCertificate>,
    feed: Vec<(u64, LogId, Position)>,
    cursor: u64,
    touches: HashMap<Hash, (ResourceId, Vec<ResourceId>)>,
}

impl Node {
    /// A device that keeps the workspace log whole.
    pub fn device(me: Identity, bootstrap: Vec<DeviceKey>) -> Self {
        let mut logs = HashMap::new();
        logs.insert(
            me.workspace_log,
            Log::new(me.workspace_log, Keeps::All, true),
        );
        Self {
            me,
            logs,
            directories: Directories::default(),
            outbox: Vec::new(),
            bootstrap,
            waiting: Vec::new(),
            origins: HashMap::new(),
            refused: Vec::new(),
            rejected: Vec::new(),
            history: HashMap::new(),
            feed_cursor: BTreeMap::new(),
            counters: Counters::default(),
            server: None,
            blobs: None,
            blob_sources: HashMap::new(),
        }
    }

    /// Gives this device a blob store.
    #[must_use]
    pub fn with_blobs(mut self, store: BlobStore) -> Self {
        self.blobs = Some(store);
        self
    }

    /// A server: a device that orders the logs placed on it and keeps all of their history
    /// in `store`.
    pub fn server(me: Identity, bootstrap: Vec<DeviceKey>, store: Box<dyn Store>) -> Self {
        let mut node = Self::device(me, bootstrap);
        node.server = Some(ServerPart {
            store,
            followers: HashMap::new(),
            certs: HashMap::new(),
            feed: Vec::new(),
            cursor: 0,
            touches: HashMap::new(),
        });
        node
    }

    pub fn key(&self) -> DeviceKey {
        self.me.key()
    }

    pub fn log(&self, id: LogId) -> Option<&Log> {
        self.logs.get(&id)
    }

    pub fn logs(&self) -> impl Iterator<Item = &Log> {
        self.logs.values()
    }

    pub fn resource(&self, log: LogId, id: ResourceId) -> Option<&Resource> {
        self.logs.get(&log)?.state().get(id)
    }

    pub fn directory(&self) -> Option<Arc<Directory>> {
        self.directories.latest()
    }

    pub fn take_outbox(&mut self) -> Vec<(DeviceKey, Message)> {
        std::mem::take(&mut self.outbox)
    }

    fn send(&mut self, to: DeviceKey, message: Message) {
        if to != self.key() {
            self.outbox.push((to, message));
        }
    }

    /// The servers placing `log`, the origin first.
    pub fn placement(&self, log: LogId) -> Vec<DeviceKey> {
        let mut out = self
            .directory()
            .map_or_else(|| self.bootstrap.clone(), |d| d.placement(log));
        if out.is_empty() {
            out.clone_from(&self.bootstrap);
        }
        out
    }

    /// The device a log's entries go to.
    pub fn origin(&self, log: LogId) -> Option<DeviceKey> {
        if let Some(l) = self.logs.get(&log)
            && l.head().origin != DeviceKey::default()
        {
            return Some(l.head().origin);
        }
        self.origins
            .get(&log)
            .copied()
            .or_else(|| self.placement(log).first().copied())
    }

    // ----- invoking -----

    /// Invokes an action on a log this device keeps, or on a new log it starts, and sends
    /// the entry to the log's origin.
    pub fn invoke(&mut self, log_id: LogId, inv: Invocation) -> Result<Hash, ApplyError> {
        let directory = self.directory();
        let origin = self.origin(log_id);
        let log = self.logs.entry(log_id).or_insert_with(|| {
            let mut l = Log::new(log_id, Keeps::All, false);
            if let Some(o) = origin {
                l.set_origin(o);
            }
            l
        });
        let entry = log.invoke(
            &self.me.signer,
            self.me.member,
            directory.as_deref(),
            inv,
            self.me.env(),
        )?;
        let id = entry.id();
        if let Some(o) = self.origin(log_id) {
            if o == self.key() {
                self.handle(
                    o,
                    Message::Submit {
                        entries: vec![entry],
                    },
                );
            } else {
                self.send(
                    o,
                    Message::Submit {
                        entries: vec![entry],
                    },
                );
            }
        }
        Ok(id)
    }

    /// Starts keeping a log: the resources `want` names, and its order from now on.
    pub fn open(&mut self, log_id: LogId, want: Want) {
        let all = matches!(want, Want::All);
        let log = self.logs.entry(log_id).or_insert_with(|| {
            Log::new(
                log_id,
                if all {
                    Keeps::All
                } else {
                    Keeps::Part(BTreeSet::new())
                },
                false,
            )
        });
        let from = log.head().position;
        let keeps = log.keeps().clone();
        let Some(server) = self.reader_for(log_id) else {
            return;
        };
        self.send(
            server,
            Message::Follow {
                log: log_id,
                from,
                keeps,
                stamps_from: self.directories.first(),
            },
        );
        self.send(server, Message::Fetch { log: log_id, want });
    }

    /// Follows the workspace log from where this device is.
    pub fn join(&mut self) {
        let ws = self.me.workspace_log;
        let from = self.logs.get(&ws).map_or(0, |l| l.head().position);
        if let Some(server) = self.reader_for(ws) {
            self.send(
                server,
                Message::Follow {
                    log: ws,
                    from,
                    keeps: Keeps::All,
                    stamps_from: self.directories.first(),
                },
            );
        }
    }

    /// Asks the servers this device reads from which of its logs moved.
    pub fn catch_up(&mut self) {
        let servers: BTreeSet<DeviceKey> = self
            .logs
            .keys()
            .filter_map(|l| self.reader_for(*l))
            .collect();
        for s in servers {
            let since = self.feed_cursor.get(&s).copied().unwrap_or(0);
            self.send(s, Message::Feed { since });
        }
    }

    /// Follows a log through another of its servers, when the one it read from is gone.
    pub fn follow_through(&mut self, log: LogId, server: DeviceKey) {
        let Some(l) = self.logs.get(&log) else { return };
        let keeps = l.keeps().clone();
        let from = l.head().position;
        self.origins.insert(log, server);
        self.send(
            server,
            Message::Follow {
                log,
                from,
                keeps,
                stamps_from: self.directories.first(),
            },
        );
    }

    /// Asks for a log's entries between two positions.
    pub fn history(&mut self, log: LogId, from: Position, to: Position) {
        if let Some(server) = self.reader_for(log) {
            self.send(server, Message::History { log, from, to });
        }
    }

    /// Drops resources from what this device keeps, and tells its server.
    pub fn forget(&mut self, log_id: LogId, ids: &[ResourceId]) {
        let Some(log) = self.logs.get_mut(&log_id) else {
            return;
        };
        log.forget(ids);
        let keeps = log.keeps().clone();
        let from = log.head().position;
        if let Some(server) = self.reader_for(log_id) {
            self.send(
                server,
                Message::Follow {
                    log: log_id,
                    from,
                    keeps,
                    stamps_from: self.directories.first(),
                },
            );
        }
    }

    fn reader_for(&self, log: LogId) -> Option<DeviceKey> {
        self.origin(log)
            .filter(|o| *o != self.key())
            .or_else(|| self.placement(log).into_iter().find(|s| *s != self.key()))
    }

    // ----- taking messages -----

    pub fn handle(&mut self, from: DeviceKey, message: Message) {
        match message {
            Message::Submit { entries } => self.on_submit(from, entries),
            Message::Accepted { .. } => {}
            Message::Refused { log, entry, reason } => self.on_refused(log, entry, reason),
            Message::Redirect {
                log,
                origin,
                entries,
            } => self.on_redirect(log, origin, entries),
            Message::Follow {
                log,
                from: position,
                keeps,
                stamps_from,
            } => self.on_follow(from, log, position, &keeps, stamps_from),
            Message::Unfollow { log } => {
                if let Some(s) = &mut self.server
                    && let Some(f) = s.followers.get_mut(&log)
                {
                    f.remove(&from);
                }
            }
            Message::Fetch { log, want } => self.on_fetch(from, log, &want),
            Message::Batches { log, batches } => self.on_batches(from, log, batches),
            Message::State {
                log,
                head,
                resources,
                covers,
                server,
                signature,
            } => self.on_state(from, log, head, resources, covers, (server, signature)),
            Message::Epoch { cert } => self.on_epoch(from, &cert),
            Message::History {
                log,
                from: start,
                to,
            } => {
                let batches = self
                    .server
                    .as_ref()
                    .and_then(|s| s.store.batches(log, start, to).ok())
                    .unwrap_or_default();
                self.send(from, Message::HistoryAnswer { log, batches });
            }
            Message::HistoryAnswer { log, batches } => {
                self.history.entry(log).or_default().extend(batches);
            }
            Message::Feed { since } => self.on_feed(from, since),
            Message::FeedAnswer { cursor, logs } => self.on_feed_answer(from, cursor, logs),
            Message::BlobGet { blob, ranges } => {
                self.on_blob_get(from, blob, &from_boundaries(&ranges));
            }
            Message::BlobData {
                blob,
                ranges,
                encoded,
            } => self.on_blob_data(from, blob, &from_boundaries(&ranges), &encoded),
            Message::BlobMissing { blob, ranges } => {
                self.on_blob_missing(from, blob, &from_boundaries(&ranges));
            }
        }
    }

    // ----- blobs -----

    /// Adds bytes to this device's blob store, to name in a field.
    pub fn add_blob(&mut self, data: impl std::io::Read, len: u64) -> Result<BlobRef, BlobError> {
        self.blobs
            .as_mut()
            .ok_or(BlobError::Missing)?
            .add(data, len)
    }

    /// Fetches `range` of a blob a resource of `log` names, from the servers placing the
    /// log, the log's reader first. Ranges this device holds are not asked for.
    pub fn fetch_blob(&mut self, log: LogId, blob: BlobRef, range: std::ops::Range<u64>) {
        let Some(store) = &self.blobs else { return };
        let missing = store.missing(blob, range);
        if missing.is_empty() {
            return;
        }
        let me = self.key();
        let mut sources: Vec<DeviceKey> = self.reader_for(log).into_iter().collect();
        for s in self.placement(log) {
            if s != me && !sources.contains(&s) {
                sources.push(s);
            }
        }
        let Some(first) = sources.first().copied() else {
            return;
        };
        self.blob_sources.insert(
            blob.hash,
            Fetching {
                blob,
                sources,
                asked: 0,
            },
        );
        self.request_blob(first, blob, &missing);
    }

    /// Asks the next device for what is still missing of every blob being fetched: what a
    /// device does when a request timed out.
    pub fn retry_blobs(&mut self) {
        let Some(store) = &self.blobs else { return };
        let mut asks = Vec::new();
        for f in self.blob_sources.values_mut() {
            f.asked = f.asked.saturating_add(1);
            if let Some(next) = f.sources.get(f.asked) {
                asks.push((*next, f.blob, store.missing(f.blob, 0..f.blob.len)));
            }
        }
        for (to, blob, missing) in asks {
            self.request_blob(to, blob, &missing);
        }
    }

    fn request_blob(&mut self, to: DeviceKey, blob: BlobRef, ranges: &ChunkRanges) {
        let clipped = ranges.clone() & blobs::all_chunks(blob);
        for piece in pieces(&clipped) {
            self.send(
                to,
                Message::BlobGet {
                    blob,
                    ranges: boundaries(&piece),
                },
            );
        }
    }

    /// Serves blob ranges to a device of the workspace.
    fn on_blob_get(&mut self, from: DeviceKey, blob: BlobRef, ranges: &ChunkRanges) {
        let member = self
            .directory()
            .is_some_and(|d| d.device_member(from).is_some() || d.is_server(from));
        let Some(store) = &self.blobs else { return };
        if !member {
            return;
        }
        let mut out = Vec::new();
        let message = match store.encode(blob, ranges, &mut out) {
            Ok(()) => Message::BlobData {
                blob,
                ranges: boundaries(ranges),
                encoded: out,
            },
            Err(_) => Message::BlobMissing {
                blob,
                ranges: boundaries(ranges),
            },
        };
        self.send(from, message);
    }

    fn on_blob_data(
        &mut self,
        from: DeviceKey,
        blob: BlobRef,
        ranges: &ChunkRanges,
        encoded: &[u8],
    ) {
        let Some(store) = &mut self.blobs else { return };
        self.counters.blob_bytes_received = self
            .counters
            .blob_bytes_received
            .saturating_add(encoded.len() as u64);
        if let Err(e) = store.decode(blob, ranges, encoded) {
            self.rejected.push((
                ResourceId::default(),
                from,
                format!("blob {:?}: {e}", blob.hash),
            ));
            self.on_blob_missing(from, blob, ranges);
        } else if store.has_all(blob.hash) {
            self.blob_sources.remove(&blob.hash);
        }
    }

    /// Asks the device after `from` for ranges `from` did not have. Each range moves on
    /// alone, so one missing piece does not skip a source for the others.
    fn on_blob_missing(&mut self, from: DeviceKey, blob: BlobRef, ranges: &ChunkRanges) {
        let Some(next) = self.blob_sources.get(&blob.hash).and_then(|f| {
            let after = f
                .sources
                .iter()
                .position(|s| *s == from)
                .map_or(0, |i| i.saturating_add(1));
            f.sources.get(after).copied()
        }) else {
            return;
        };
        self.request_blob(next, blob, ranges);
    }

    /// Fetches the blobs an entry names that this server lacks: from `from` first, then
    /// from the device that made the entry, which added the bytes. A server ordering the
    /// entry may not hold them yet when another server asks it.
    fn fetch_named_blobs(&mut self, from: DeviceKey, author: DeviceKey, body: &Body) {
        let Some(store) = &self.blobs else { return };
        let mut named = Vec::new();
        blobs::in_action(&body.action, &body.args, &mut named);
        let wanted: Vec<(BlobRef, ChunkRanges)> = named
            .into_iter()
            .filter(|b| !store.has_all(b.hash))
            .map(|b| (b, store.missing(b, 0..b.len)))
            .collect();
        let me = self.key();
        for (blob, missing) in wanted {
            let f = self
                .blob_sources
                .entry(blob.hash)
                .or_insert_with(|| Fetching {
                    blob,
                    sources: vec![from],
                    asked: 0,
                });
            if author != me && !f.sources.contains(&author) {
                f.sources.push(author);
            }
            self.request_blob(from, blob, &missing);
        }
    }

    /// The blobs the resources this device keeps name: the ones it must not drop.
    pub fn pinned_blobs(&self) -> BTreeSet<Hash> {
        let mut out = Vec::new();
        for l in self.logs.values() {
            for r in l.state().resources() {
                blobs::in_resource(r, &mut out);
            }
        }
        out.into_iter().map(|b| b.hash).collect()
    }

    fn on_refused(&mut self, log: LogId, entry: Hash, reason: String) {
        let directory = self.directory();
        let env = self.me.env();
        // An entry no longer pending was already refused when the order arrived.
        if let Some(l) = self.logs.get_mut(&log)
            && let Some(also) = l.drop_pending(entry, directory.as_deref(), env)
        {
            self.refused.push((log, entry, reason));
            self.refused
                .extend(also.into_iter().map(|(e, why)| (log, e.id(), why)));
        }
    }

    fn on_redirect(&mut self, log: LogId, origin: DeviceKey, entries: Vec<Entry>) {
        self.origins.insert(log, origin);
        if let Some(l) = self.logs.get_mut(&log)
            && l.head().position == 0
        {
            l.set_origin(origin);
        }
        if !entries.is_empty() {
            self.send(origin, Message::Submit { entries });
        }
    }

    fn on_state(
        &mut self,
        from: DeviceKey,
        log: LogId,
        head: Head,
        resources: Vec<Resource>,
        covers: Covers,
        (server, signature): (DeviceKey, Signature),
    ) {
        let trusted = self.directory().map_or_else(
            || self.bootstrap.contains(&server),
            |d| d.is_server(server) || self.bootstrap.contains(&server),
        );
        if !trusted
            || !state_signed(
                server,
                log,
                &head,
                covers,
                resources_hash(&resources),
                &signature,
            )
        {
            return;
        }
        self.counters.resources_received = self
            .counters
            .resources_received
            .saturating_add(resources.len() as u64);
        let env = self.me.env();
        let ws = self.me.workspace_log;
        let keeps = if covers == Covers::Whole {
            Keeps::All
        } else {
            Keeps::Part(BTreeSet::new())
        };
        let l = self
            .logs
            .entry(log)
            .or_insert_with(|| Log::new(log, keeps, log == ws));
        l.absorb(head, resources, covers, &self.directories, env);
        if log == ws {
            self.record_directory();
        }
        self.after_change(from, log);
    }

    fn on_feed_answer(&mut self, from: DeviceKey, cursor: u64, logs: Vec<(LogId, Position)>) {
        self.feed_cursor.insert(from, cursor);
        for (log, position) in logs {
            if let Some(l) = self.logs.get(&log)
                && l.head().position < position
            {
                let keeps = l.keeps().clone();
                let at = l.head().position;
                self.send(
                    from,
                    Message::Follow {
                        log,
                        from: at,
                        keeps,
                        stamps_from: self.directories.first(),
                    },
                );
            }
        }
    }

    fn record_directory(&mut self) {
        if let Some(ws) = self.logs.get(&self.me.workspace_log)
            && let Some((timeline, from)) = ws.timeline()
        {
            let head = ws.head().position;
            self.directories.follow(
                self.me.workspace,
                self.me.workspace_log,
                timeline,
                from,
                head,
            );
        }
    }

    /// After a log changed: retry what waited on the workspace, fetch what went stale.
    fn after_change(&mut self, from: DeviceKey, log: LogId) {
        if log == self.me.workspace_log {
            let waiting = std::mem::take(&mut self.waiting);
            for (f, m) in waiting {
                self.handle(f, m);
            }
            if self.server.is_some() {
                self.place_workspace_followers();
            }
        }
        if let Some(l) = self.logs.get(&log)
            && !l.stale().is_empty()
        {
            let ids: Vec<ResourceId> = l.stale().iter().copied().collect();
            self.send(
                from,
                Message::Fetch {
                    log,
                    want: Want::Ids(ids),
                },
            );
        }
    }

    fn on_batches(
        &mut self,
        from: DeviceKey,
        log_id: LogId,
        batches: Vec<(Batch, Vec<Option<Entry>>)>,
    ) {
        let ws = self.me.workspace_log;
        if !self.logs.contains_key(&log_id) {
            // A server learns of a log placed on it from the origin's first batches.
            let placed = self.server.is_some() && self.placement(log_id).contains(&self.key());
            if !placed && log_id != ws {
                return;
            }
            let mut l = Log::new(log_id, Keeps::All, log_id == ws);
            if let Some((b, _)) = batches.first() {
                l.set_origin(b.header.origin);
            }
            self.logs.insert(log_id, l);
        }
        let mut rest = batches.into_iter();
        while let Some((batch, entries)) = rest.next() {
            let env = self.me.env();
            let Some(l) = self.logs.get_mut(&log_id) else {
                return;
            };
            if batch.last() <= l.head().position && batch.header.epoch <= l.head().epoch {
                continue;
            }
            match l.apply_batch(&batch, &entries, &self.directories, env) {
                Ok(applied) => {
                    for (_, _, outcome) in &applied.outcomes {
                        match outcome {
                            Outcome::Applied(_) => {
                                self.counters.entries_applied =
                                    self.counters.entries_applied.saturating_add(1);
                            }
                            Outcome::Skipped => {
                                self.counters.entries_skipped =
                                    self.counters.entries_skipped.saturating_add(1);
                            }
                            _ => {}
                        }
                    }
                    for (entry, reason) in applied.refused {
                        self.refused.push((log_id, entry.id(), reason));
                    }
                    if log_id == ws {
                        self.record_directory();
                    }
                    if self.server.is_some() {
                        let full: Vec<Entry> = entries.iter().flatten().cloned().collect();
                        if full.len() == batch.header.entries.len() {
                            self.publish(log_id, &batch, &full);
                            for e in &full {
                                if let Some(body) = e.open(self.me.sealer.as_ref()) {
                                    self.fetch_named_blobs(from, e.envelope.device, &body);
                                }
                            }
                        }
                    }
                    self.after_change(from, log_id);
                }
                Err(LogError::NeedWorkspace(_)) => {
                    let mut waiting = vec![(batch, entries)];
                    waiting.extend(rest);
                    self.waiting.push((
                        from,
                        Message::Batches {
                            log: log_id,
                            batches: waiting,
                        },
                    ));
                    return;
                }
                // A gap, or batches this device cannot check: ask again from its head, and
                // the server covers what it cannot check as resources.
                Err(LogError::NotNext | LogError::StampTooOld(_)) => {
                    let keeps = l.keeps().clone();
                    let at = l.head().position;
                    self.send(
                        from,
                        Message::Follow {
                            log: log_id,
                            from: at,
                            keeps,
                            stamps_from: self.directories.first(),
                        },
                    );
                    return;
                }
                Err(e) => {
                    self.rejected.push((log_id, from, e.to_string()));
                    return;
                }
            }
        }
    }

    fn on_epoch(&mut self, from: DeviceKey, cert: &EpochCertificate) {
        let servers = self.directory().map(|d| d.servers()).unwrap_or_default();
        let Some(l) = self.logs.get_mut(&cert.log) else {
            return;
        };
        let Ok(Some(resend)) = l.adopt_epoch(cert, &servers) else {
            return;
        };
        if let Some(s) = &mut self.server {
            s.certs.insert(cert.log, cert.clone());
        }
        let pending: Vec<Entry> = l.pending_entries().cloned().collect();
        let stale = !l.stale().is_empty();
        let keeps = l.keeps().clone();
        let at = l.head().position;
        let mut entries = resend;
        entries.extend(pending);
        if cert.origin != self.key() {
            if !entries.is_empty() {
                self.send(cert.origin, Message::Submit { entries });
            }
            self.send(
                cert.origin,
                Message::Follow {
                    log: cert.log,
                    from: at,
                    keeps,
                    stamps_from: self.directories.first(),
                },
            );
        }
        if stale {
            self.after_change(from, cert.log);
        }
    }

    // ----- the server's part -----

    /// Where entries for `log` are ordered: its origin, or for a log not started yet the
    /// first server placing it (this server, for the workspace log it is founding).
    fn submit_origin(&self, log_id: LogId) -> DeviceKey {
        let me = self.key();
        match self.logs.get(&log_id).map(|l| l.head().origin) {
            Some(o) if o != DeviceKey::default() => o,
            _ if log_id == self.me.workspace_log && self.directory().is_none() => me,
            _ => self.placement(log_id).first().copied().unwrap_or(me),
        }
    }

    fn on_submit(&mut self, from: DeviceKey, entries: Vec<Entry>) {
        if self.server.is_none() {
            return;
        }
        let mut by_log: Vec<(LogId, Vec<Entry>)> = Vec::new();
        for e in entries {
            match by_log.last_mut() {
                Some((log, list)) if *log == e.envelope.log => list.push(e),
                _ => by_log.push((e.envelope.log, vec![e])),
            }
        }
        for (log_id, entries) in by_log {
            let me = self.key();
            let ws = self.me.workspace_log;
            let origin = self.submit_origin(log_id);
            if origin != me {
                self.send(
                    from,
                    Message::Redirect {
                        log: log_id,
                        origin,
                        entries,
                    },
                );
                continue;
            }
            // Nothing ordered yet: this submit starts the log (every device holds an empty
            // workspace log from the start, so presence alone does not say).
            let created = self
                .logs
                .get(&log_id)
                .is_none_or(|l| l.head().position == 0);
            let l = self
                .logs
                .entry(log_id)
                .or_insert_with(|| Log::new(log_id, Keeps::All, log_id == ws));
            l.set_origin(me);
            let mut accepted = Vec::new();
            for e in entries {
                let id = e.id();
                let directory = self.directories.latest().unwrap_or_default();
                let Some(l) = self.logs.get(&log_id) else {
                    break;
                };
                if log_id != ws && l.open_grants().is_some_and(|g| g != directory.position) {
                    self.cut(log_id);
                }
                let env = self.me.env();
                let Some(l) = self.logs.get_mut(&log_id) else {
                    break;
                };
                let body = e.open(self.me.sealer.as_ref());
                let author = e.envelope.device;
                match l.admit(e, &directory, env) {
                    Ok(position) => {
                        if let Some(b) = &body {
                            self.fetch_named_blobs(from, author, b);
                        }
                        if let (Some(s), Some(b)) = (&mut self.server, body) {
                            s.touches.insert(id, (b.target, b.touches));
                        }
                        accepted.push((id, position));
                    }
                    Err(reason) => self.send(
                        from,
                        Message::Refused {
                            log: log_id,
                            entry: id,
                            reason,
                        },
                    ),
                }
            }
            if created {
                // The servers placing the new log, and the device that started it, follow it.
                let mut followers: Vec<DeviceKey> = self
                    .placement(log_id)
                    .into_iter()
                    .filter(|s| *s != me)
                    .collect();
                followers.push(from);
                if let Some(s) = &mut self.server {
                    let f = s.followers.entry(log_id).or_default();
                    for device in followers {
                        f.insert(device, Keeps::All);
                    }
                }
            }
            self.cut(log_id);
            if log_id == ws {
                self.record_directory();
                self.after_change(from, log_id);
            }
            if !accepted.is_empty() {
                self.send(
                    from,
                    Message::Accepted {
                        log: log_id,
                        entries: accepted,
                    },
                );
            }
        }
    }

    /// Signs what this origin admitted as a batch, stores it and sends it to followers.
    fn cut(&mut self, log_id: LogId) {
        let signer = Arc::clone(&self.me.signer);
        let Some(l) = self.logs.get_mut(&log_id) else {
            return;
        };
        let Some((batch, entries)) = l.cut(&signer) else {
            return;
        };
        self.publish(log_id, &batch, &entries);
    }

    fn publish(&mut self, log_id: LogId, batch: &Batch, entries: &[Entry]) {
        let sealer = Arc::clone(&self.me.sealer);
        let Some(s) = &mut self.server else { return };
        if s.store.append(log_id, batch, entries).is_err() {
            return;
        }
        s.cursor = s.cursor.saturating_add(1);
        s.feed.push((s.cursor, log_id, batch.last()));
        let mut sends = Vec::new();
        if let Some(followers) = s.followers.get_mut(&log_id) {
            for (device, keeps) in followers.iter_mut() {
                let mut out = Vec::with_capacity(entries.len());
                for e in entries {
                    let id = e.id();
                    let (target, touches) = match s.touches.get(&id) {
                        Some(t) => t.clone(),
                        None => match e.open(sealer.as_ref()) {
                            Some(b) => {
                                s.touches.insert(id, (b.target, b.touches.clone()));
                                (b.target, b.touches)
                            }
                            None => (ResourceId::default(), Vec::new()),
                        },
                    };
                    if keeps.concerns(target, &touches) {
                        if let Keeps::Part(set) = keeps {
                            set.extend(touches.iter().copied());
                        }
                        out.push(Some(e.clone()));
                    } else {
                        out.push(None);
                    }
                }
                sends.push((
                    *device,
                    Message::Batches {
                        log: log_id,
                        batches: vec![(batch.clone(), out)],
                    },
                ));
            }
        }
        if s.touches.len() > 1 << 16 {
            s.touches.clear();
        }
        for (to, m) in sends {
            self.send(to, m);
        }
    }

    /// Makes every server follow the workspace log, once this server orders it.
    fn place_workspace_followers(&mut self) {
        let ws = self.me.workspace_log;
        let me = self.key();
        let Some(l) = self.logs.get(&ws) else { return };
        if l.head().origin != me {
            return;
        }
        let servers = self.directory().map(|d| d.servers()).unwrap_or_default();
        let head = l.head().position;
        let mut new = Vec::new();
        if let Some(s) = &mut self.server {
            let f = s.followers.entry(ws).or_default();
            for server in servers {
                if server != me && !f.contains_key(&server) {
                    f.insert(server, Keeps::All);
                    new.push(server);
                }
            }
        }
        for server in new {
            self.on_follow(server, ws, 0, &Keeps::All, 0);
            let _ = head;
        }
    }

    /// The stored batches after `position` for a follower, when the gap is short, the
    /// server still has them, and the follower can check them: a batch stamped before its
    /// copy of the grants begins cannot be, so that stretch goes as resources instead.
    fn tail_batches(
        &self,
        log_id: LogId,
        position: Position,
        head: Position,
        keeps: &Keeps,
        stamps_from: Position,
    ) -> Option<Vec<(Batch, Vec<Option<Entry>>)>> {
        let store = &self.server.as_ref()?.store;
        let first = store.first(log_id).unwrap_or(u64::MAX);
        let short = head.saturating_sub(position) <= TAIL && first <= position.saturating_add(1);
        if !short || (!keeps.is_all() && position == 0) {
            return None;
        }
        let stored = store
            .batches(log_id, position.saturating_add(1), head)
            .ok()?;
        let checkable = log_id == self.me.workspace_log
            || stored.iter().all(|(b, _)| b.header.grants >= stamps_from);
        if !checkable {
            return None;
        }
        Some(
            stored
                .into_iter()
                .filter(|(b, _)| b.header.first > position)
                .map(|(b, entries)| {
                    (
                        b,
                        entries
                            .into_iter()
                            .map(|e| self.filter_entry(e, keeps))
                            .collect(),
                    )
                })
                .collect(),
        )
    }

    fn on_follow(
        &mut self,
        from: DeviceKey,
        log_id: LogId,
        position: Position,
        keeps: &Keeps,
        stamps_from: Position,
    ) {
        if self.server.is_none() {
            return;
        }
        let Some(l) = self.logs.get(&log_id) else {
            if let Some(origin) = self
                .placement(log_id)
                .into_iter()
                .find(|s| *s != self.key())
            {
                self.send(
                    from,
                    Message::Redirect {
                        log: log_id,
                        origin,
                        entries: Vec::new(),
                    },
                );
            }
            return;
        };
        let head = l.head();
        let cert = self
            .server
            .as_ref()
            .and_then(|s| s.certs.get(&log_id).cloned());
        if let Some(s) = &mut self.server {
            s.followers
                .entry(log_id)
                .or_default()
                .insert(from, keeps.clone());
        }
        if let Some(cert) = cert {
            self.send(from, Message::Epoch { cert });
        }
        if position >= head.position {
            return;
        }
        if let Some(batches) =
            self.tail_batches(log_id, position, head.position, keeps, stamps_from)
        {
            self.send(
                from,
                Message::Batches {
                    log: log_id,
                    batches,
                },
            );
            return;
        }
        let Some(l) = self.logs.get(&log_id) else {
            return;
        };
        let whole = keeps.is_all() && position == 0;
        let resources: Vec<Resource> = if whole {
            l.state().resources().cloned().collect()
        } else {
            l.changed_since(position)
                .into_iter()
                .filter(|r| keeps.contains(r.id))
                .cloned()
                .collect()
        };
        self.send_state(
            from,
            log_id,
            resources,
            if whole {
                Covers::Whole
            } else {
                Covers::Since(position)
            },
        );
    }

    fn filter_entry(&self, entry: Entry, keeps: &Keeps) -> Option<Entry> {
        if keeps.is_all() {
            return Some(entry);
        }
        let body: Body = entry.open(self.me.sealer.as_ref())?;
        keeps.concerns(body.target, &body.touches).then_some(entry)
    }

    fn on_fetch(&mut self, from: DeviceKey, log_id: LogId, want: &Want) {
        if self.server.is_none() {
            return;
        }
        let Some(l) = self.logs.get(&log_id) else {
            if let Some(origin) = self
                .placement(log_id)
                .into_iter()
                .find(|s| *s != self.key())
            {
                self.send(
                    from,
                    Message::Redirect {
                        log: log_id,
                        origin,
                        entries: Vec::new(),
                    },
                );
            }
            return;
        };
        let state = l.state();
        let (ids, whole): (Vec<ResourceId>, bool) = match want {
            Want::Ids(ids) => (
                ids.iter()
                    .copied()
                    .filter(|id| state.contains(*id))
                    .collect(),
                false,
            ),
            Want::Children {
                parent,
                field,
                skip,
                limit,
            } => {
                let mut ids = vec![*parent];
                ids.extend(state.children(*parent, field, *skip as usize, *limit as usize));
                (ids, false)
            }
            Want::All => (state.ids().collect(), true),
        };
        let resources: Vec<Resource> = ids
            .iter()
            .filter_map(|id| state.get(*id).cloned())
            .collect();
        if let Some(s) = &mut self.server
            && let Some(Keeps::Part(set)) =
                s.followers.get_mut(&log_id).and_then(|f| f.get_mut(&from))
        {
            set.extend(ids.iter().copied());
        }
        self.send_state(
            from,
            log_id,
            resources,
            if whole { Covers::Whole } else { Covers::Asked },
        );
    }

    fn send_state(
        &mut self,
        to: DeviceKey,
        log_id: LogId,
        resources: Vec<Resource>,
        covers: Covers,
    ) {
        let Some(l) = self.logs.get(&log_id) else {
            return;
        };
        let head = l.head();
        let signature = sign_state(
            &self.me.signer,
            log_id,
            &head,
            covers,
            resources_hash(&resources),
        );
        let server = self.key();
        self.send(
            to,
            Message::State {
                log: log_id,
                head,
                resources,
                covers,
                server,
                signature,
            },
        );
    }

    fn on_feed(&mut self, from: DeviceKey, since: u64) {
        let Some(s) = &self.server else { return };
        let start = s.feed.partition_point(|(c, _, _)| *c <= since);
        let mut latest: BTreeMap<LogId, Position> = BTreeMap::new();
        for (_, log, position) in s.feed.iter().skip(start) {
            if s.followers.get(log).is_some_and(|f| f.contains_key(&from)) {
                latest.insert(*log, *position);
            }
        }
        let cursor = s.cursor;
        self.send(
            from,
            Message::FeedAnswer {
                cursor,
                logs: latest.into_iter().collect(),
            },
        );
    }

    /// Signs a certificate moving `log` to `origin`, as one of the workspace's servers.
    pub fn sign_epoch(&self, cert: &mut EpochCertificate) {
        if self.server.is_some() {
            cert.sign(&self.me.signer);
        }
    }

    /// A certificate for this server to order `log` from its head on.
    pub fn propose_epoch(&self, log: LogId) -> Option<EpochCertificate> {
        let head = self.logs.get(&log)?.head();
        Some(EpochCertificate::new(
            log,
            head.epoch.saturating_add(1),
            self.key(),
            head,
        ))
    }

    /// Takes over `log` as its origin with a certificate a majority signed, and tells the
    /// followers it knows.
    pub fn take_over(&mut self, cert: &EpochCertificate) -> bool {
        let servers = self.directory().map(|d| d.servers()).unwrap_or_default();
        let Some(l) = self.logs.get_mut(&cert.log) else {
            return false;
        };
        if l.adopt_epoch(cert, &servers).is_err() || l.head().origin != self.key() {
            return false;
        }
        let mut followers: BTreeSet<DeviceKey> = self
            .server
            .as_ref()
            .and_then(|s| s.followers.get(&cert.log))
            .map(|f| f.keys().copied().collect())
            .unwrap_or_default();
        followers.extend(servers.iter().copied().filter(|s| *s != self.key()));
        if let Some(s) = &mut self.server {
            s.certs.insert(cert.log, cert.clone());
        }
        for f in followers {
            self.send(f, Message::Epoch { cert: cert.clone() });
        }
        true
    }

    /// Writes a checkpoint of every log this server keeps and syncs its store.
    pub fn checkpoint(&mut self) -> std::io::Result<()> {
        let Some(s) = &mut self.server else {
            return Ok(());
        };
        for l in self.logs.values() {
            s.store.put_checkpoint(&l.checkpoint())?;
        }
        s.store.sync()
    }

    /// The store's stored batches of a log, for tests.
    pub fn stored(&self, log: LogId) -> Vec<(Batch, Vec<Entry>)> {
        self.server
            .as_ref()
            .and_then(|s| s.store.batches(log, 1, u64::MAX).ok())
            .unwrap_or_default()
    }
}
