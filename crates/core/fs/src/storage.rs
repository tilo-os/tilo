//! Canonical sync-storage accounting and conservative local hydration eviction. It
//! reasons over CRDT node identities and content hashes, never host paths, so
//! symlinks cannot escape the workspace namespace.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow};
use iroh_blobs::Hash;
use tilo_fs_client::storage::{
    CacheFreed, EvictionReport, EvictionSelection, ResidencySplit, ResidencySummary,
    STORAGE_FRAMING, StorageAggregate, StorageRequest, StorageResponse, SyncStorageSnapshot,
    SyncedFileState, WorkspaceResidency,
};

use crate::availability::{
    AvailabilityRegistry, DocumentAvailability, EntryKind, SnapshotPinIndex,
};
use crate::clock::unix_now_ms;
use crate::eviction::{EvictionCoordinator, EvictionPlan, EvictionQueue, EvictionRequestId};
use crate::namespace::{NodeKind, ROOT_INO};
use crate::store::area::Retention;
use crate::{Hydrator, Namespace};
use tilo_lock::MutexRecover as _;

#[derive(Clone)]
pub struct StorageAuthority {
    namespace: Arc<Mutex<Namespace>>,
    hydrator: Arc<Hydrator>,
    dirty: Arc<Mutex<crate::fs::WriteStages>>,
    /// Settings shares the same durable authority as FUSE, and never treats a
    /// daemon-lifetime hydration source as durability.
    availability: Option<Arc<Mutex<AvailabilityRegistry>>>,
    eviction_queue: Option<Arc<tokio::sync::Mutex<EvictionQueue>>>,
    eviction: Arc<tokio::sync::Mutex<()>>,
    workspace: String,
    /// The person's prefetch switch and cache budget; `None` answers policy
    /// requests with an error.
    cache_policy: Option<Arc<crate::cache_policy::CachePolicies>>,
}

/// Serve the narrow storage protocol. The caller owns socket placement and
/// permissions; no document bytes or mutation operations are exposed here.
pub async fn serve(listener: tilo_socket::tokio::Listener, authority: StorageAuthority) {
    loop {
        let Ok((mut stream, _)) = listener.accept().await else {
            continue;
        };
        let authority = authority.clone();
        tokio::spawn(async move {
            while let Ok(Some(request)) = STORAGE_FRAMING
                .read_value_async::<_, StorageRequest>(&mut stream)
                .await
            {
                let response = match request {
                    StorageRequest::Snapshot => {
                        StorageResponse::Snapshot(authority.snapshot().await)
                    }
                    StorageRequest::Evict { selected } => match authority.evict(selected).await {
                        Ok(report) => StorageResponse::Evicted(report),
                        Err(error) => StorageResponse::Error(error.to_string()),
                    },
                    StorageRequest::CachePolicy => authority.cache_policy(None).await,
                    StorageRequest::SetCachePolicy(policy) => {
                        authority.cache_policy(Some(policy)).await
                    }
                    StorageRequest::Residency => {
                        StorageResponse::Residency(authority.residency().await)
                    }
                    StorageRequest::FreeCache { workspace } => {
                        match authority.free_cache(&workspace).await {
                            Ok(freed) => StorageResponse::CacheFreed(freed),
                            Err(error) => StorageResponse::Error(error.to_string()),
                        }
                    }
                    StorageRequest::KeepHere { workspace, keep } => {
                        match authority.keep_here(&workspace, keep) {
                            Ok(()) => StorageResponse::Kept { keep },
                            Err(error) => StorageResponse::Error(error.to_string()),
                        }
                    }
                    StorageRequest::PinFile {
                        workspace,
                        path,
                        keep,
                    } => match authority.pin_file(&workspace, &path, keep) {
                        Ok(pinned) => StorageResponse::Pinned { pinned },
                        Err(error) => StorageResponse::Error(error.to_string()),
                    },
                };
                if STORAGE_FRAMING
                    .write_value_async(&mut stream, &response)
                    .await
                    .is_err()
                {
                    break;
                }
            }
        });
    }
}

#[derive(Clone)]
struct FileBlobs {
    state: SyncedFileState,
}

struct LogicalFile {
    identity: String,
    inode: u64,
    path: String,
    logical_bytes: u64,
    hash: Option<Hash>,
    document_id: fs_protocol::FileDocumentId,
    mtime: u64,
}

impl StorageAuthority {
    pub fn new(
        namespace: Arc<Mutex<Namespace>>,
        hydrator: Arc<Hydrator>,
        dirty: Arc<Mutex<crate::fs::WriteStages>>,
        availability: Option<Arc<Mutex<AvailabilityRegistry>>>,
        eviction_queue: Option<Arc<tokio::sync::Mutex<EvictionQueue>>>,
        workspace: impl Into<String>,
    ) -> Self {
        Self {
            namespace,
            hydrator,
            dirty,
            availability,
            eviction_queue,
            eviction: Arc::new(tokio::sync::Mutex::new(())),
            workspace: workspace.into(),
            cache_policy: None,
        }
    }

    #[must_use]
    pub fn with_cache_policy(mut self, policies: Arc<crate::cache_policy::CachePolicies>) -> Self {
        self.cache_policy = Some(policies);
        self
    }

    /// The policy in force, after replacing it with `set` if given. A smaller budget
    /// evicts at once, so it runs off the async workers.
    async fn cache_policy(
        &self,
        set: Option<tilo_fs_client::storage::CachePolicy>,
    ) -> StorageResponse {
        let Some(policies) = self.cache_policy.clone() else {
            return StorageResponse::Error("this mount keeps no cache policy".into());
        };
        let answer = tokio::task::spawn_blocking(move || match set {
            Some(policy) => policies.set(policy),
            None => Ok(policies.current()),
        })
        .await;
        match answer {
            Ok(Ok(policy)) => StorageResponse::CachePolicy(policy),
            Ok(Err(error)) => StorageResponse::Error(format!("{error:#}")),
            Err(error) => StorageResponse::Error(error.to_string()),
        }
    }

    fn logical_files(&self) -> Vec<LogicalFile> {
        let mut ns = self.namespace.lock_recover();
        ns.live_node_ids()
            .into_iter()
            .filter_map(|identity| {
                let entry = ns.entry_for_node(&identity)?;
                if entry.kind != NodeKind::File {
                    return None;
                }
                let inode = ns.inode_for_node(&identity)?;
                let path = ns.path_for(inode)?;
                let document_id = ns.document_id_for(inode)?;
                Some(LogicalFile {
                    identity,
                    inode,
                    path,
                    logical_bytes: entry.size,
                    hash: entry.hash,
                    document_id,
                    mtime: entry.mtime,
                })
            })
            .collect()
    }

    /// The accounting entry for one logical file: content-less files (never written)
    /// report their logical size as already hydrated; the rest ask the hydrator for
    /// real residency.
    async fn file_blobs(
        &self,
        file: LogicalFile,
        dirty: &HashSet<u64>,
        by_id: &HashMap<fs_protocol::FileDocumentId, &DocumentAvailability>,
        pin_index: &mut SnapshotPinIndex<'_>,
        plans: &HashMap<fs_protocol::FileDocumentId, Option<EvictionPlan>>,
    ) -> FileBlobs {
        let LogicalFile {
            identity,
            inode,
            path,
            logical_bytes,
            hash,
            document_id,
            mtime,
        } = file;
        let is_dirty = dirty.contains(&inode);
        let record = by_id.get(&document_id).copied();
        let is_pinned = pin_index.is_pinned(document_id);
        let Some(hash) = hash else {
            return FileBlobs {
                state: SyncedFileState {
                    workspace: self.workspace.clone(),
                    app: app_from_path(&path),
                    logical_path: path,
                    identity,
                    inode,
                    version: format!("namespace-{mtime}"),
                    logical_bytes,
                    hydrated_bytes: logical_bytes,
                    remote_only: false,
                    dirty: is_dirty,
                    pinned: is_pinned,
                    in_flight: false,
                    remotely_durable: false,
                    reclaimable_bytes: 0,
                },
            };
        };
        let residence = self.hydrator.residency(hash).await;
        // A signed `ReplicaAckV1` persisted in AvailabilityRegistry is the only
        // durability proof Settings may project; Hydrator peer/source state is
        // transport telemetry and resets at exit.
        let durable = record.is_some_and(has_fresh_signed_ack);
        let in_flight =
            residence.in_flight || record.is_some_and(|record| record.transfer.phase.is_active());
        let reclaimable = if !is_dirty && !is_pinned && !in_flight && durable {
            plans
                .get(&document_id)
                .and_then(Option::as_ref)
                .map_or(0, |plan| plan.reclaimable_bytes)
        } else {
            0
        };
        FileBlobs {
            state: SyncedFileState {
                workspace: self.workspace.clone(),
                app: app_from_path(&path),
                logical_path: path,
                identity,
                inode,
                version: hex::encode(hash.as_bytes()),
                logical_bytes,
                hydrated_bytes: residence.hydrated_bytes,
                remote_only: residence.remote_only,
                dirty: is_dirty,
                pinned: is_pinned,
                in_flight,
                remotely_durable: durable,
                reclaimable_bytes: reclaimable,
            },
        }
    }

    pub async fn snapshot(&self) -> SyncStorageSnapshot {
        let logical = self.logical_files();
        let online = self.hydrator.has_source();
        let dirty = self.dirty_inodes();
        let records = self.records();
        let by_id: HashMap<fs_protocol::FileDocumentId, &DocumentAvailability> = records
            .iter()
            .map(|record| (record.document_id, record))
            .collect();
        let mut pin_index = SnapshotPinIndex::new(&records);
        // One captured registry generation and one superset history catalog serve
        // every row. Only rows that can plausibly be allowed enter the expensive
        // exact payload catalog; the coordinator still adds every resident, pinned
        // and retained root needed to prove shared-chunk safety.
        let target_ids =
            snapshot_candidate_ids(&logical, &dirty, &by_id, &mut pin_index, unix_now_ms());
        let plans = match self.coordinator() {
            Ok(coordinator) => coordinator
                .batch_safe_plans(&target_ids)
                .await
                .unwrap_or_default(),
            Err(_) => HashMap::new(),
        };

        let mut details = Vec::with_capacity(logical.len());
        for file in logical {
            details.push(
                self.file_blobs(file, &dirty, &by_id, &mut pin_index, &plans)
                    .await,
            );
        }

        let files = details.into_iter().map(|f| f.state).collect::<Vec<_>>();
        SyncStorageSnapshot {
            online,
            workspaces: aggregate(files.iter().map(|f| (&f.workspace, f))),
            apps: aggregate(files.iter().filter_map(|f| f.app.as_ref().map(|a| (a, f)))),
            files,
        }
    }

    fn dirty_inodes(&self) -> HashSet<u64> {
        self.dirty.lock_recover().keys().copied().collect()
    }

    fn records(&self) -> Vec<DocumentAvailability> {
        self.availability
            .as_ref()
            .map_or_else(Vec::new, |registry| {
                registry.lock_recover().records().cloned().collect()
            })
    }

    fn root_document(&self) -> Option<fs_protocol::FileDocumentId> {
        self.namespace.lock_recover().document_id_for(ROOT_INO)
    }

    fn check_workspace(&self, workspace: &str) -> Result<()> {
        anyhow::ensure!(
            workspace == self.workspace,
            "this device mounts no workspace named {workspace}"
        );
        Ok(())
    }

    /// What this device holds of the workspace, split by what losing the device
    /// would cost (`classify`), as counts and never a path.
    pub async fn residency(&self) -> ResidencySummary {
        let logical = self.logical_files();
        let dirty = self.dirty_inodes();
        let records = self.records();
        let by_id: HashMap<_, _> = records
            .iter()
            .map(|record| (record.document_id, record))
            .collect();
        // A pin reaches every file below the folder it is set on, whether
        // or not the file has a record of its own yet.
        let pinned: HashSet<u64> = {
            let mut ns = self.namespace.lock_recover();
            logical
                .iter()
                .filter(|file| kept_by_policy(&mut ns, file.inode, &by_id))
                .map(|file| file.inode)
                .collect()
        };
        let held_elsewhere = self
            .availability
            .as_ref()
            .map(|registry| registry.lock_recover().held_elsewhere())
            .unwrap_or_default();
        let files = self.hydrator.store.files();
        let mut split = ResidencySplit::default();
        for file in logical {
            let unsaved = dirty.contains(&file.inode);
            let facts = match file.hash {
                // Never written: whatever it holds is staged here.
                None => FileFacts {
                    local_bytes: file.logical_bytes,
                    unsaved,
                    ..FileFacts::default()
                },
                Some(hash) => {
                    let residence = self.hydrator.residency(hash).await;
                    FileFacts {
                        local_bytes: residence.hydrated_bytes,
                        unsaved,
                        pinned: pinned.contains(&file.inode),
                        cached: files
                            .entry(hash.as_bytes())
                            .is_some_and(|entry| entry.retention == Retention::Cached),
                        acknowledged: held_elsewhere.contains(hash.as_bytes()),
                        fetched: residence.remotely_durable,
                    }
                }
            };
            add_to(&mut split, &facts);
        }
        let kept_here = self.root_document().is_some_and(|root| {
            by_id
                .get(&root)
                .is_some_and(|record| record.policy == fs_protocol::AvailabilityPolicy::Pinned)
        });
        ResidencySummary {
            workspaces: vec![WorkspaceResidency {
                workspace: self.workspace.clone(),
                kept_here,
                split,
            }],
        }
    }

    /// Drop the workspace's cache: the content this device fetched from another one
    /// and keeps only to open it again quickly. What is being written or fetched
    /// right now stays; pinned and local-only content is never cache.
    ///
    /// # Errors
    ///
    /// `workspace` is not this one, or an entry's removal cannot be recorded.
    pub async fn free_cache(&self, workspace: &str) -> Result<CacheFreed> {
        self.check_workspace(workspace)?;
        let _exclusive = self.eviction.lock().await;
        let dirty = self.dirty_inodes();
        let mut keys = self
            .logical_files()
            .into_iter()
            .filter(|file| !dirty.contains(&file.inode))
            .filter_map(|file| file.hash)
            .filter(|hash| !self.hydrator.is_fetching(*hash))
            .map(|hash| *hash.as_bytes())
            .collect::<Vec<_>>();
        keys.sort_unstable();
        keys.dedup();
        let files = Arc::clone(self.hydrator.store.files());
        tokio::task::spawn_blocking(move || drop_cached(&files, &keys)).await?
    }

    /// Keep the whole workspace on this device ("Keep offline" on its root), or stop
    /// keeping it. Pinned content is fetched in the background.
    ///
    /// # Errors
    ///
    /// `workspace` is not this one, or the policy cannot be recorded.
    pub fn keep_here(&self, workspace: &str, keep: bool) -> Result<()> {
        self.check_workspace(workspace)?;
        let registry = self
            .availability
            .as_ref()
            .ok_or_else(|| anyhow!("durable availability registry is unavailable"))?;
        let root = self
            .root_document()
            .ok_or_else(|| anyhow!("the workspace has no root record"))?;
        let policy = if keep {
            fs_protocol::AvailabilityPolicy::Pinned
        } else {
            fs_protocol::AvailabilityPolicy::Automatic
        };
        registry
            .lock_recover()
            .set_policy_along(&[(root, EntryKind::Directory, None)], policy)?;
        Ok(())
    }

    /// Keep one file of this workspace on this device ("Keep offline"), or stop keeping it:
    /// the file's own policy, which its folder's pin reaches while that stands. Answers whether
    /// the file stands pinned itself now.
    ///
    /// # Errors
    ///
    /// `workspace` is not this one, `path` names no entry of it, or the policy cannot be
    /// recorded.
    pub fn pin_file(&self, workspace: &str, path: &str, keep: bool) -> Result<bool> {
        self.check_workspace(workspace)?;
        let registry = self
            .availability
            .as_ref()
            .ok_or_else(|| anyhow!("durable availability registry is unavailable"))?;
        let (document_id, ancestry) = {
            let mut ns = self.namespace.lock_recover();
            let ino = ns
                .resolve_path_ino(path.trim_matches('/'))
                .ok_or_else(|| anyhow!("{path} is no file of this workspace"))?;
            let document_id = ns
                .document_id_for(ino)
                .ok_or_else(|| anyhow!("{path} is no file of this workspace"))?;
            let mut ancestry = Vec::new();
            let mut cursor = Some(ino);
            while let Some(current) = cursor {
                let id = ns
                    .document_id_for(current)
                    .ok_or_else(|| anyhow!("{path} is no file of this workspace"))?;
                let attr = ns
                    .getattr(current)
                    .ok_or_else(|| anyhow!("{path} is no file of this workspace"))?;
                let kind = if attr.kind == crate::node::FileType::Directory {
                    EntryKind::Directory
                } else {
                    EntryKind::File
                };
                let parent = ns
                    .parent_ino(current)
                    .and_then(|parent| ns.document_id_for(parent));
                ancestry.push((id, kind, parent));
                cursor = ns.parent_ino(current);
            }
            ancestry.reverse();
            drop(ns);
            (document_id, ancestry)
        };
        let policy = if keep {
            fs_protocol::AvailabilityPolicy::Pinned
        } else {
            fs_protocol::AvailabilityPolicy::Automatic
        };
        let mut registry = registry.lock_recover();
        registry.set_policy_along(&ancestry, policy)?;
        Ok(registry
            .get(document_id)
            .is_some_and(|record| record.policy == fs_protocol::AvailabilityPolicy::Pinned))
    }

    /// # Errors
    ///
    /// Safe eviction uses the durable, exact-version record protocol. It can queue
    /// while offline only when a fresh persisted signed receipt already proves an
    /// eligible replica; it never promotes a live Hydrator peer to durability and
    /// never directly deletes a blob.
    pub async fn evict(&self, selected: Vec<EvictionSelection>) -> Result<EvictionReport> {
        let _exclusive = self.eviction.lock().await;
        let mut report = EvictionReport::default();
        for request in selected {
            let Some(file) = self
                .logical_files()
                .into_iter()
                .find(|file| file.identity == request.identity && file.inode == request.inode)
            else {
                report
                    .skipped
                    .push(format!("{} changed since preview", request.identity));
                continue;
            };
            if file
                .hash
                .map(|hash| hex::encode(hash.as_bytes()))
                .as_deref()
                != Some(&request.version)
            {
                report
                    .skipped
                    .push(format!("{} changed since preview", file.path));
                continue;
            }
            let still_dirty = self.dirty.lock_recover().contains_key(&file.inode);
            if still_dirty {
                report
                    .skipped
                    .push(format!("{} has unsaved changes", file.path));
                continue;
            }
            let Some(expected_hash) = file.hash else {
                report
                    .skipped
                    .push(format!("{} changed since preview", file.path));
                continue;
            };
            match self
                .enqueue_canonical_eviction(
                    file.document_id,
                    expected_hash,
                    file.identity.clone(),
                    file.inode,
                )
                .await
            {
                Ok((request_id, plan)) => {
                    if self.observe_once(file.document_id, request_id).await? {
                        report.evicted_files = report.evicted_files.saturating_add(1);
                        report.freed_bytes =
                            report.freed_bytes.saturating_add(plan.reclaimable_bytes);
                    } else {
                        report.queued_files = report.queued_files.saturating_add(1);
                        self.spawn_observer(file.document_id, request_id);
                    }
                }
                Err(error) => report.skipped.push(format!("{}: {error}", file.path)),
            }
        }
        Ok(report)
    }

    async fn enqueue_canonical_eviction(
        &self,
        document_id: fs_protocol::FileDocumentId,
        expected_hash: Hash,
        identity: String,
        inode: u64,
    ) -> Result<(EvictionRequestId, EvictionPlan)> {
        let namespace = Arc::clone(&self.namespace);
        let dirty = Arc::clone(&self.dirty);
        let store = Arc::clone(&self.hydrator.store);
        let coordinator = self.coordinator()?;
        let runtime = coordinator.handoff_runtime();
        coordinator
            .prepare_with_handoff(
                document_id,
                crate::eviction::EvictionMode::Safe,
                None,
                Some(expected_hash),
                move |plan, existing_request, queue, registry, catalog, now_ms| {
                    // `write` establishes dirtiness before it can publish a replacement
                    // namespace revision, so holding both guards keeps local and remote
                    // mutation out between token validation and removal.
                    let dirty = dirty.lock_recover();
                    let mut namespace = namespace.lock_recover();
                    validate_live_eviction_token(
                        &mut namespace,
                        &dirty,
                        &identity,
                        inode,
                        document_id,
                        expected_hash,
                    )?;
                    let request_id = match existing_request {
                        Some(request_id) => request_id,
                        None => queue.enqueue(plan, now_ms)?.id,
                    };
                    runtime.block_on(store.evict_request(
                        queue,
                        request_id,
                        registry,
                        catalog,
                        now_ms,
                        crate::availability::EvictionRequirements::default(),
                    ))?;
                    Ok(request_id)
                },
            )
            .await
    }

    async fn observe_once(
        &self,
        document_id: fs_protocol::FileDocumentId,
        request_id: EvictionRequestId,
    ) -> Result<bool> {
        self.coordinator()?
            .observe_once(document_id, request_id)
            .await
    }

    fn spawn_observer(
        &self,
        document_id: fs_protocol::FileDocumentId,
        request_id: EvictionRequestId,
    ) {
        if let Ok(coordinator) = self.coordinator() {
            coordinator.spawn_observer(document_id, request_id);
        }
    }

    fn coordinator(&self) -> Result<EvictionCoordinator> {
        Ok(EvictionCoordinator::new(
            Arc::clone(&self.hydrator),
            self.availability
                .as_ref()
                .ok_or_else(|| anyhow!("durable availability registry is unavailable"))?
                .clone(),
            self.eviction_queue
                .as_ref()
                .ok_or_else(|| anyhow!("durable eviction queue is unavailable"))?
                .clone(),
        ))
    }
}

fn app_from_path(path: &str) -> Option<String> {
    let mut parts = path.trim_start_matches('/').split('/');
    match (parts.next(), parts.next()) {
        (Some("apps" | "app"), Some(app)) if !app.is_empty() => Some(app.to_string()),
        _ => None,
    }
}

/// Whether another device proved it holds this content.
///
/// Nothing acknowledges replicas since the tree became the record, so Settings
/// offers only the destructive release, and says so.
fn has_fresh_signed_ack(_document: &DocumentAvailability) -> bool {
    false
}

fn has_fresh_signed_ack_at(_document: &DocumentAvailability, _now: u64) -> bool {
    false
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Holding {
    Pinned,
    Replicated,
    OnlyHere,
    Cache,
}

#[allow(
    clippy::struct_excessive_bools,
    reason = "each flag is an independent fact from its own source, not a state machine"
)]
#[derive(Clone, Copy, Debug, Default)]
struct FileFacts {
    local_bytes: u64,
    unsaved: bool,
    pinned: bool,
    cached: bool,
    /// Another device signed a receipt for its current version. An expired one
    /// counts: a content id is immutable, and this only says where else the bytes
    /// are, it never permits dropping them.
    acknowledged: bool,
    fetched: bool,
}

/// Where a file's bytes here stand. Another device is known to hold it when it
/// signed a receipt for the current version, or when the bytes came from a peer
/// (cache, or fetched in this run); without either, and while it has unsaved
/// changes, it is only here, pinned or not. `None` when it has no bytes here.
fn classify(facts: &FileFacts) -> Option<Holding> {
    if facts.local_bytes == 0 {
        return None;
    }
    let elsewhere = facts.acknowledged || facts.cached || facts.fetched;
    Some(if facts.unsaved || !elsewhere {
        Holding::OnlyHere
    } else if facts.pinned {
        Holding::Pinned
    } else if facts.cached {
        Holding::Cache
    } else {
        Holding::Replicated
    })
}

fn add_to(split: &mut ResidencySplit, facts: &FileFacts) {
    let bytes = facts.local_bytes;
    let total = match classify(facts) {
        None => return,
        Some(Holding::Pinned) => &mut split.pinned_bytes,
        Some(Holding::Replicated) => &mut split.replicated_bytes,
        Some(Holding::Cache) => &mut split.cache_bytes,
        Some(Holding::OnlyHere) => {
            split.only_here_files = split.only_here_files.saturating_add(1);
            &mut split.only_here_bytes
        }
    };
    *total = total.saturating_add(bytes);
}

fn kept_by_policy(
    ns: &mut Namespace,
    ino: u64,
    records: &HashMap<fs_protocol::FileDocumentId, &DocumentAvailability>,
) -> bool {
    let mut cursor = Some(ino);
    // A namespace is a tree; the bound only keeps a corrupt one finite.
    for _ in 0..MAX_POLICY_DEPTH {
        let Some(current) = cursor else {
            return false;
        };
        if ns
            .document_id_for(current)
            .and_then(|id| records.get(&id))
            .is_some_and(|record| record.policy == fs_protocol::AvailabilityPolicy::Pinned)
        {
            return true;
        }
        cursor = ns.parent_ino(current);
    }
    false
}

const MAX_POLICY_DEPTH: usize = 4096;

/// Remove the cached entries among `keys` from the content store's file
/// area. Entries of any other retention stay.
fn drop_cached(files: &crate::store::area::FileArea, keys: &[[u8; 32]]) -> Result<CacheFreed> {
    let mut freed = CacheFreed::default();
    for key in keys {
        let Some(entry) = files.entry(key) else {
            continue;
        };
        if entry.retention != Retention::Cached {
            continue;
        }
        files.remove(key)?;
        freed.files = freed.files.saturating_add(1);
        freed.freed_bytes = freed.freed_bytes.saturating_add(entry.resident);
    }
    Ok(freed)
}

fn snapshot_candidate_ids(
    logical: &[LogicalFile],
    dirty: &HashSet<u64>,
    by_id: &HashMap<fs_protocol::FileDocumentId, &DocumentAvailability>,
    pin_index: &mut SnapshotPinIndex<'_>,
    now: u64,
) -> Vec<fs_protocol::FileDocumentId> {
    logical
        .iter()
        .filter(|file| {
            file.hash.is_some()
                && !dirty.contains(&file.inode)
                && by_id.get(&file.document_id).copied().is_some_and(|record| {
                    !record.transfer.phase.is_active()
                        && !pin_index.is_pinned(file.document_id)
                        && has_fresh_signed_ack_at(record, now)
                })
        })
        .map(|file| file.document_id)
        .collect()
}

/// Verify the live namespace token at the destructive authorization boundary, after
/// all catalog I/O. Availability and history can lag namespace CRDT application, so
/// neither is a substitute for this check.
fn validate_live_eviction_token<Stage>(
    namespace: &mut Namespace,
    dirty: &HashMap<u64, Stage>,
    identity: &str,
    inode: u64,
    document_id: fs_protocol::FileDocumentId,
    expected_hash: Hash,
) -> Result<()> {
    if dirty.contains_key(&inode) {
        anyhow::bail!("workspace changed during eviction authorization");
    }
    let matches = namespace.inode_for_node(identity) == Some(inode)
        && namespace.document_id_for(inode) == Some(document_id)
        && namespace
            .entry_for_node(identity)
            .is_some_and(|entry| entry.hash == Some(expected_hash));
    if !matches {
        anyhow::bail!("workspace changed during eviction authorization");
    }
    Ok(())
}

fn aggregate<'a>(
    items: impl Iterator<Item = (&'a String, &'a SyncedFileState)>,
) -> Vec<StorageAggregate> {
    let mut out = HashMap::<String, StorageAggregate>::new();
    for (owner, file) in items {
        let item = out
            .entry(owner.clone())
            .or_insert_with(|| StorageAggregate {
                owner: owner.clone(),
                ..StorageAggregate::default()
            });
        item.logical_bytes = item.logical_bytes.saturating_add(file.logical_bytes);
        item.local_bytes = item.local_bytes.saturating_add(file.hydrated_bytes);
        item.remote_only_bytes = item
            .remote_only_bytes
            .saturating_add(file.logical_bytes.saturating_sub(file.hydrated_bytes));
        item.reclaimable_bytes = item
            .reclaimable_bytes
            .saturating_add(file.reclaimable_bytes);
        item.files = item.files.saturating_add(1);
    }
    let mut out = out.into_values().collect::<Vec<_>>();
    out.sort_by(|a, b| a.owner.cmp(&b.owner));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::namespace::ROOT_INO;

    /// A frame is a little-endian length then postcard, a closed peer reads as the end, and a
    /// frame over the size limit or cut short is refused.
    #[tokio::test]
    async fn storage_frames_carry_a_length_then_postcard_and_refuse_bad_frames() {
        let (mut client, mut server) = tokio::net::UnixStream::pair().unwrap();
        let mut wire = Vec::new();
        STORAGE_FRAMING
            .write_value_async(&mut wire, &StorageResponse::Error("no".into()))
            .await
            .unwrap();
        assert_eq!(wire, [4, 0, 0, 0, 2, 2, b'n', b'o']);

        tokio::io::AsyncWriteExt::write_all(&mut client, &[1, 0, 0, 0, 0])
            .await
            .unwrap();
        drop(client);
        let request: Option<StorageRequest> =
            STORAGE_FRAMING.read_value_async(&mut server).await.unwrap();
        assert!(matches!(request, Some(StorageRequest::Snapshot)));
        let closed: Option<StorageRequest> =
            STORAGE_FRAMING.read_value_async(&mut server).await.unwrap();
        assert!(closed.is_none());

        let oversized = (16_u32 * 1024 * 1024 + 1).to_le_bytes();
        assert!(matches!(
            STORAGE_FRAMING
                .read_value_async::<_, StorageRequest>(&mut &oversized[..])
                .await,
            Err(wire_frame::FrameError::TooLarge(_))
        ));
        let truncated = [2, 0, 0, 0, 1];
        assert!(matches!(
            STORAGE_FRAMING
                .read_value_async::<_, StorageRequest>(&mut &truncated[..])
                .await,
            Err(wire_frame::FrameError::Truncated)
        ));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn the_cache_policy_is_set_and_read_through_the_socket() {
        use tilo_fs_client::storage::{CachePolicy, MIN_CACHE_BUDGET_BYTES, StorageClient};
        let dir = tempfile::tempdir().unwrap();
        let hydrator = Arc::new(Hydrator::new(
            Arc::new(crate::store::ContentStore::memory()),
        ));
        let heuristics = Arc::new(crate::smart::Heuristics::new(Arc::clone(&hydrator)));
        let (policies, loaded) = crate::cache_policy::CachePolicies::load(
            Some(dir.path().join(crate::cache_policy::CACHE_POLICY_FILE)),
            Arc::clone(&heuristics),
            Arc::clone(hydrator.store.files()),
        );
        loaded.unwrap();
        let authority = StorageAuthority::new(
            Arc::new(Mutex::new(Namespace::new("storage").unwrap())),
            Arc::clone(&hydrator),
            Arc::new(Mutex::new(HashMap::new())),
            None,
            None,
            "work",
        )
        .with_cache_policy(Arc::new(policies));
        let socket = dir.path().join("storage.sock");
        let server = tokio::spawn(serve(
            tokio::net::UnixListener::bind(&socket).unwrap(),
            authority,
        ));

        let wanted = CachePolicy {
            prefetch: false,
            budget_bytes: Some(MIN_CACHE_BUDGET_BYTES * 4),
        };
        let (applied, read, refused) = tokio::task::spawn_blocking(move || {
            let mut client = StorageClient::connect(&socket).unwrap();
            let applied = client.set_cache_policy(wanted).unwrap();
            let read = client.cache_policy().unwrap();
            let refused = client.set_cache_policy(CachePolicy {
                prefetch: true,
                budget_bytes: Some(1),
            });
            (applied, read, refused)
        })
        .await
        .unwrap();
        assert_eq!((applied, read), (wanted, wanted));
        assert!(refused.is_err(), "a budget below the minimum is refused");
        assert!(!heuristics.prefetch_enabled());
        assert_eq!(hydrator.store.files().budget(), MIN_CACHE_BUDGET_BYTES * 4);

        server.abort();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_file_is_kept_offline_and_released_through_the_socket() {
        use tilo_fs_client::storage::StorageClient;
        let dir = tempfile::tempdir().unwrap();
        let namespace = Arc::new(Mutex::new(Namespace::new("storage").unwrap()));
        namespace
            .lock()
            .unwrap()
            .make_folder("", "album", 1)
            .expect("a folder");
        let hydrator = Arc::new(Hydrator::new(
            Arc::new(crate::store::ContentStore::memory()),
        ));
        let registry = Arc::new(Mutex::new(
            AvailabilityRegistry::open(dir.path().join("availability.json")).unwrap(),
        ));
        let authority = StorageAuthority::new(
            Arc::clone(&namespace),
            hydrator,
            Arc::new(Mutex::new(HashMap::new())),
            Some(Arc::clone(&registry)),
            None,
            "work",
        );
        let socket = dir.path().join("storage.sock");
        let server = tokio::spawn(serve(
            tokio::net::UnixListener::bind(&socket).unwrap(),
            authority,
        ));

        let (kept, released, refused) = tokio::task::spawn_blocking(move || {
            let mut client = StorageClient::connect(&socket).unwrap();
            let kept = client.pin_file("work", "album", true).unwrap();
            let released = client.pin_file("work", "album", false).unwrap();
            let refused = client.pin_file("elsewhere", "album", true);
            (kept, released, refused)
        })
        .await
        .unwrap();
        assert!(kept, "a file kept offline answers that it is pinned");
        assert!(
            !released,
            "a file released answers that it is not pinned itself"
        );
        assert!(refused.is_err(), "another workspace is refused");

        server.abort();
    }

    tilo_test_env::scenario! {
        fn storage_is_attributed_and_reclaimed_fail_closed;

        phase local_bytes_are_split_by_what_losing_the_device_costs;
        {
            let held = |facts: FileFacts| FileFacts {
                local_bytes: 10,
                ..facts
            };
            let mut split = ResidencySplit::default();
            for (facts, holding) in [
                (FileFacts::default(), None),
                (held(FileFacts::default()), Some(Holding::OnlyHere)),
                (
                    held(FileFacts {
                        pinned: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::OnlyHere),
                ),
                (
                    held(FileFacts {
                        acknowledged: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::Replicated),
                ),
                (
                    held(FileFacts {
                        fetched: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::Replicated),
                ),
                (
                    held(FileFacts {
                        cached: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::Cache),
                ),
                (
                    held(FileFacts {
                        cached: true,
                        pinned: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::Pinned),
                ),
                (
                    held(FileFacts {
                        acknowledged: true,
                        cached: true,
                        pinned: true,
                        unsaved: true,
                        ..FileFacts::default()
                    }),
                    Some(Holding::OnlyHere),
                ),
            ] {
                assert_eq!(classify(&facts), holding, "{facts:?}");
                add_to(&mut split, &facts);
            }
            assert_eq!(
                split,
                ResidencySplit {
                    pinned_bytes: 10,
                    replicated_bytes: 20,
                    only_here_bytes: 30,
                    only_here_files: 3,
                    cache_bytes: 10,
                }
            );
            assert_eq!(split.total_bytes(), 70);
        }

        phase storage_attribution_and_candidates_fail_closed;
        {
            {
                assert_eq!(
                    app_from_path("/apps/org.tilo.Notes/a"),
                    Some("org.tilo.Notes".into())
                );
                assert_eq!(app_from_path("/personal/notes"), None);
                assert_eq!(app_from_path("/apps"), None);
            }
            {
                let record = fs_protocol::FileDocumentId::new();
                let missing_parent = fs_protocol::FileDocumentId::new();
                let mut row = DocumentAvailability::new(record, crate::availability::EntryKind::File);
                row.parent = Some(missing_parent);
                assert!(crate::availability::pinned_in_snapshot(&[row], record));
            }
            {
                let document_id = fs_protocol::FileDocumentId::new();
                let logical = vec![LogicalFile {
                    identity: "candidate".into(),
                    inode: 7,
                    path: "/candidate".into(),
                    logical_bytes: 1,
                    hash: Some(Hash::from([1; 32])),
                    document_id,
                    mtime: 0,
                }];
                let mut dirty = HashSet::new();
                dirty.insert(7);
                let mut record =
                    DocumentAvailability::new(document_id, crate::availability::EntryKind::File);
                record.current_hash = Some(crate::availability::test_hash());
                let records = [record];
                let by_id: HashMap<_, _> = records.iter().map(|r| (r.document_id, r)).collect();
                let mut pin_index = SnapshotPinIndex::new(&records);
                assert!(snapshot_candidate_ids(&logical, &dirty, &by_id, &mut pin_index, unix_now_ms()).is_empty());
            }
        }

        phase reclamation_tokens_and_leases_block_racing_mutation;
        {
            {
                let file = SyncedFileState {
                    workspace: "work".into(),
                    app: None,
                    logical_path: "/a".into(),
                    identity: "stable-node".into(),
                    inode: 9,
                    version: "version-a".into(),
                    logical_bytes: 1,
                    hydrated_bytes: 1,
                    remote_only: false,
                    dirty: false,
                    pinned: false,
                    in_flight: false,
                    remotely_durable: true,
                    reclaimable_bytes: 1,
                };
                let selection = EvictionSelection::from(&file);
                assert_eq!(selection.identity, file.identity);
                assert_eq!(selection.inode, file.inode);
                assert_eq!(selection.version, file.version);
            }
            {
                let namespace = Arc::new(Mutex::new(Namespace::new("storage-token").unwrap()));
                let dirty = Arc::new(Mutex::new(HashMap::<u64, Vec<u8>>::new()));
                let expected = Hash::from([7; 32]);
                let inode = namespace
                    .lock()
                    .unwrap()
                    .create_file(ROOT_INO, "report.txt", Some(&expected), 1, 1)
                    .unwrap();
                let (identity, document_id) = {
                    let namespace = namespace.lock().unwrap();
                    (
                        namespace.id_for_ino(inode).unwrap().to_owned(),
                        namespace.document_id_for(inode).unwrap(),
                    )
                };
                assert!(
                    validate_live_eviction_token(
                        &mut namespace.lock().unwrap(),
                        &dirty.lock().unwrap(),
                        &identity,
                        inode,
                        document_id,
                        expected,
                    )
                    .is_ok()
                );

                let replacement = Hash::from([8; 32]);
                assert!(
                    namespace
                        .lock()
                        .unwrap()
                        .set_content(inode, Some(&replacement), 1, 2)
                );
                assert!(
                    validate_live_eviction_token(
                        &mut namespace.lock().unwrap(),
                        &dirty.lock().unwrap(),
                        &identity,
                        inode,
                        document_id,
                        expected,
                    )
                    .is_err()
                );

                assert!(
                    namespace
                        .lock()
                        .unwrap()
                        .set_content(inode, Some(&expected), 1, 3)
                );
                dirty.lock().unwrap().insert(inode, Vec::new());
                assert!(
                    validate_live_eviction_token(
                        &mut namespace.lock().unwrap(),
                        &dirty.lock().unwrap(),
                        &identity,
                        inode,
                        document_id,
                        expected,
                    )
                    .is_err()
                );
            }
            {
                let namespace = Arc::new(Mutex::new(Namespace::new("storage-lease").unwrap()));
                let dirty = Arc::new(Mutex::new(HashMap::<u64, Vec<u8>>::new()));
                let expected = Hash::from([9; 32]);
                let inode = namespace
                    .lock()
                    .unwrap()
                    .create_file(ROOT_INO, "lease.txt", Some(&expected), 1, 1)
                    .unwrap();
                let (identity, document_id) = {
                    let namespace = namespace.lock().unwrap();
                    (
                        namespace.id_for_ino(inode).unwrap().to_owned(),
                        namespace.document_id_for(inode).unwrap(),
                    )
                };

                let dirty_lease = dirty.lock().unwrap();
                let mut namespace_lease = namespace.lock().unwrap();
                assert!(
                    validate_live_eviction_token(
                        &mut namespace_lease,
                        &dirty_lease,
                        &identity,
                        inode,
                        document_id,
                        expected,
                    )
                    .is_ok()
                );
                assert!(namespace.try_lock().is_err());
                assert!(dirty.try_lock().is_err());
                drop(namespace_lease);
                drop(dirty_lease);
                assert!(namespace.try_lock().is_ok());
                assert!(dirty.try_lock().is_ok());
            }
        }
    }

    #[test]
    fn freeing_the_cache_drops_only_cached_entries() {
        let dir = tempfile::tempdir().unwrap();
        let area = crate::store::area::FileArea::open(dir.path(), u64::MAX).unwrap();
        let (cached, local, pinned) = ([1; 32], [2; 32], [3; 32]);
        area.adopt_bytes(&cached, &[7; 100], Retention::Cached, &[])
            .unwrap();
        area.adopt_bytes(&local, &[7; 200], Retention::LocalOnly, &[])
            .unwrap();
        area.adopt_bytes(&pinned, &[7; 300], Retention::Pinned, &[])
            .unwrap();
        let freed = drop_cached(&area, &[cached, local, pinned, [4; 32]]).unwrap();
        assert_eq!(
            freed,
            CacheFreed {
                files: 1,
                freed_bytes: 100
            }
        );
        assert!(area.entry(&cached).is_none());
        assert!(area.entry(&local).is_some() && area.entry(&pinned).is_some());
    }

    #[tokio::test]
    async fn the_authority_reports_frees_and_keeps_a_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(crate::ContentStore::memory());
        let hydrator = Arc::new(Hydrator::new(Arc::clone(&store)));
        let namespace = Arc::new(Mutex::new(Namespace::new("residency").unwrap()));
        let registry = Arc::new(Mutex::new(
            AvailabilityRegistry::open(dir.path().join("availability.json")).unwrap(),
        ));
        let size = crate::content::FILE_BACKED_MIN + 1;
        let mut hashes = Vec::new();
        let mut inodes = Vec::new();
        for (name, byte) in [
            ("authored.bin", 1_u8),
            ("fetched.bin", 2),
            ("backed-up.bin", 3),
        ] {
            let hash = store
                .write_content(&vec![byte; usize::try_from(size).unwrap()])
                .await
                .unwrap()
                .unwrap();
            inodes.push(
                namespace
                    .lock()
                    .unwrap()
                    .create_file(ROOT_INO, name, Some(&hash), size, 1)
                    .unwrap(),
            );
            hashes.push(hash);
        }
        store
            .files()
            .set_retention(hashes[1].as_bytes(), Retention::Cached)
            .unwrap();
        let backed_up = namespace
            .lock()
            .unwrap()
            .document_id_for(inodes[2])
            .unwrap();
        let mut record = DocumentAvailability::new(backed_up, EntryKind::File);
        record.current_hash = Some(crate::availability::test_hash());
        registry.lock().unwrap().put(record).unwrap();
        let authority = StorageAuthority::new(
            namespace,
            hydrator,
            Arc::new(Mutex::new(crate::fs::WriteStages::new())),
            Some(registry),
            None,
            "notes",
        );

        let summary = authority.residency().await;
        let [workspace] = summary.workspaces.as_slice() else {
            panic!("one workspace: {summary:?}");
        };
        assert_eq!(workspace.workspace, "notes");
        assert!(!workspace.kept_here);
        assert_eq!(
            workspace.split.only_here_files, 2,
            "authored and backed-up content with no proof elsewhere: {workspace:?}"
        );
        assert!(workspace.split.only_here_bytes >= 2 * size);
        assert!(workspace.split.cache_bytes >= size);
        assert_eq!(
            workspace.split.replicated_bytes, 0,
            "nothing proves another device holds a copy: {workspace:?}"
        );
        assert_eq!(workspace.split.pinned_bytes, 0);

        assert!(authority.keep_here("elsewhere", true).is_err());
        authority.keep_here("notes", true).unwrap();
        let summary = authority.residency().await;
        let workspace = &summary.workspaces[0];
        assert!(workspace.kept_here);
        assert!(
            workspace.split.pinned_bytes >= size
                && workspace.split.cache_bytes == 0
                && workspace.split.replicated_bytes == 0,
            "kept content that came from elsewhere is pinned: {workspace:?}"
        );
        assert_eq!(
            workspace.split.only_here_files, 2,
            "keeping it here does not make authored content safe"
        );
        authority.keep_here("notes", false).unwrap();

        assert!(authority.free_cache("elsewhere").await.is_err());
        let freed = authority.free_cache("notes").await.unwrap();
        assert_eq!(freed.files, 1);
        assert!(freed.freed_bytes >= size);
        assert!(store.files().entry(hashes[1].as_bytes()).is_none());
        assert!(
            store.files().entry(hashes[0].as_bytes()).is_some(),
            "authored content is never cache"
        );
        let summary = authority.residency().await;
        assert_eq!(summary.workspaces[0].split.cache_bytes, 0);
        assert!(!summary.workspaces[0].kept_here);
    }
}
