//! Idle workspace hibernation and transparent wake-on-demand.
//!
//! Cold hosted workspaces are evicted from RAM to disk — closing their resident
//! Automerge documents, `StatePeer`, `DirectSync` channels, `SharedStore`, and
//! per-workspace follower/push/surface tasks — while keeping only a compact
//! [`HibernatedWorkspace`] routing stub + metadata summary in memory so listings
//! and existence checks answer without waking.
//!
//! Any action, read, or incoming `DirectSync` link targeting a hibernated
//! workspace transparently wakes it (coalescing concurrent wakes so disk open
//! runs once per workspace).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_server_protocol::WorkspaceId;
use tokio::sync::{Mutex as AsyncMutex, watch};

use super::{HostedWorkspace, WeakWorkspaces, WorkspaceSummary, Workspaces};
use tilo_server_protocol::workspaces::WorkspaceListing;

/// Compact routing stub + cached metadata retained in RAM while a hosted
/// workspace's heavy state (Automerge docs, `StatePeer`, `DirectSync`, tasks)
/// is evicted to disk.
#[derive(Clone)]
pub(crate) struct HibernatedWorkspace {
    pub(crate) workspace: String,
    pub(crate) path: PathBuf,
    pub(crate) summary: WorkspaceSummary,
    pub(crate) listing: WorkspaceListing,
    pub(crate) published: bool,
}

/// Thread-safe registry of currently hibernated workspaces, keyed by workspace UUID string.
#[derive(Default)]
pub(crate) struct HibernatedMap {
    entries: std::sync::RwLock<HashMap<String, HibernatedWorkspace>>,
}

impl HibernatedMap {
    pub(crate) fn get(&self, workspace: &str) -> Option<HibernatedWorkspace> {
        self.entries.read_recover().get(workspace).cloned()
    }

    pub(crate) fn contains_key(&self, workspace: &str) -> bool {
        self.entries.read_recover().contains_key(workspace)
    }

    pub(crate) fn insert(&self, workspace: String, stub: HibernatedWorkspace) {
        self.entries.write_recover().insert(workspace, stub);
    }

    pub(crate) fn remove(&self, workspace: &str) -> Option<HibernatedWorkspace> {
        self.entries.write_recover().remove(workspace)
    }

    pub(crate) fn values(&self) -> Vec<HibernatedWorkspace> {
        self.entries.read_recover().values().cloned().collect()
    }

    pub(crate) fn keys(&self) -> Vec<String> {
        self.entries.read_recover().keys().cloned().collect()
    }

    pub(crate) fn len(&self) -> usize {
        self.entries.read_recover().len()
    }
}

type WakeOutcome = Result<Arc<AsyncMutex<HostedWorkspace>>, String>;

/// Maximum concurrent disk opens when waking hibernated workspaces so a burst
/// of wakes does not spawn hundreds of blocking OS threads / malloc arenas.
const WAKE_CONCURRENCY: usize = 16;

fn wake_semaphore() -> &'static Arc<tokio::sync::Semaphore> {
    static SEM: std::sync::OnceLock<Arc<tokio::sync::Semaphore>> = std::sync::OnceLock::new();
    SEM.get_or_init(|| Arc::new(tokio::sync::Semaphore::new(WAKE_CONCURRENCY)))
}

/// Coalesces concurrent wake requests for the same hibernated workspace so its
/// files are opened from disk once.
#[derive(Default)]
pub(crate) struct WakingSlots {
    inflight: std::sync::Mutex<HashMap<String, watch::Receiver<Option<WakeOutcome>>>>,
}

/// Per-workspace background task abort handles (follower, content intake, push
/// loop, surface asks, surface-arrival follower) aborted when a workspace
/// hibernates, is released, or is deleted.
#[derive(Default)]
pub(crate) struct WorkspaceTasks {
    handles: std::sync::Mutex<HashMap<String, Vec<tokio::task::AbortHandle>>>,
}

impl WorkspaceTasks {
    pub(crate) fn track(&self, workspace: &str, handle: tokio::task::AbortHandle) {
        self.handles
            .lock_recover()
            .entry(workspace.to_owned())
            .or_default()
            .push(handle);
    }

    pub(crate) fn abort_all(&self, workspace: &str) {
        let handles = self.handles.lock_recover().remove(workspace);
        if let Some(handles) = handles {
            for handle in handles {
                handle.abort();
            }
        }
    }
}

/// Return freed heap pages from glibc arenas back to the OS after evicting
/// workspaces so RSS/PSS reflects the evicted memory immediately.
fn trim_allocator() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        unsafe extern "C" {
            fn malloc_trim(pad: usize) -> std::ffi::c_int;
        }
        // SAFETY: `malloc_trim(0)` is a thread-safe glibc hint to release free
        // top-of-heap arena pages back to the kernel.
        #[allow(
            unsafe_code,
            reason = "glibc malloc_trim(0) releases freed heap pages to the OS"
        )]
        unsafe {
            let _ = malloc_trim(0);
        }
    }
}

impl Workspaces {
    /// Track a background task belonging to `workspace` so hibernation/teardown
    /// aborts it immediately and releases its `DirectSync` / `Replica` references.
    pub(super) fn track_workspace_task(&self, workspace: &str, handle: tokio::task::AbortHandle) {
        self.inner.workspace_tasks.track(workspace, handle);
    }

    /// Abort all tracked background tasks for `workspace`.
    pub(super) fn abort_workspace_tasks(&self, workspace: &str) {
        self.inner.workspace_tasks.abort_all(workspace);
    }

    /// Whether `workspace` is currently hibernated on disk.
    #[must_use]
    pub fn is_hibernated(&self, workspace: &str) -> bool {
        self.inner.hibernated.contains_key(workspace)
    }

    /// Number of workspaces currently hibernated (stub-only in RAM).
    #[must_use]
    pub fn hibernated_count(&self) -> usize {
        self.inner.hibernated.len()
    }

    /// Number of workspaces currently resident in RAM.
    #[must_use]
    pub fn resident_count(&self) -> usize {
        self.inner.workspaces.len()
    }

    /// Evict a single cold hosted workspace from RAM to disk, leaving only its
    /// [`HibernatedWorkspace`] routing stub + summary in memory.
    ///
    /// Returns `Ok(true)` if the workspace was hibernated, `Ok(false)` if it was
    /// already hibernated, not hosted here, is a member copy, or has active peer
    /// links.
    pub async fn hibernate(&self, workspace: &str) -> Result<bool, String> {
        let Some(state) = self.inner.workspaces.get_passive(workspace) else {
            return Ok(false);
        };
        let mut hosted = state.lock().await;
        // Re-verify it is still resident after acquiring its lock.
        if !self.inner.workspaces.contains_key(workspace) {
            return Ok(false);
        }
        // Only hibernate hosted workspaces (not member copies actively syncing with a host).
        if hosted.member.is_some() {
            return Ok(false);
        }
        let workspace_id = hosted.workspace_id();
        // Never drop an active live peer connection.
        if self
            .inner
            .direct
            .link(workspace_id)
            .is_some_and(|link| link.has_active_links())
        {
            return Ok(false);
        }
        // Ensure any unkept member writes are durable before closing files.
        if hosted.unkept {
            hosted.keep_followed()?;
        }
        let stub = HibernatedWorkspace {
            workspace: hosted.workspace().to_owned(),
            path: hosted.path.clone(),
            // The list a sleeping workspace refuses with is its governance's own, everyone it
            // lists: one built for a listing leaves out this host's own person, who may be the
            // owner a change of hands gave the workspace to, and would refuse them before the
            // workspace could be woken.
            summary: hosted.summary(),
            listing: hosted.listing(),
            published: Self::entry_of(&hosted).is_listed(),
        };
        // Flush and close change-log / peer-parts file handles on a blocking thread.
        let files = hosted.parts.files();
        tokio::task::spawn_blocking(move || files.close())
            .await
            .map_err(|error| error.to_string())??;

        // Publish the hibernated stub BEFORE removing from the resident map so
        // no concurrent caller ever observes the workspace as absent.
        self.inner.hibernated.insert(workspace.to_owned(), stub);
        self.inner.workspaces.remove(workspace);
        self.inner.readings.forget(workspace);
        self.inner.followers.lock_recover().remove(workspace);
        self.abort_workspace_tasks(workspace);
        self.inner.direct.release(workspace_id);
        self.inner.store.close_writer(workspace_id);
        tilo_peer_state::evict_workspace_caches(workspace);
        drop(std::mem::take(&mut hosted.holders));
        crate::workspace_io::evict(&self.inner.host.workspaces, workspace_id).await;
        drop(hosted);
        drop(state);
        Ok(true)
    }

    /// Hibernate all hosted workspaces that have been idle for at least `idle_for`
    /// (pass `Duration::ZERO` to hibernate every eligible resident workspace).
    /// Returns the number of workspaces evicted.
    pub async fn hibernate_idle(&self, idle_for: Duration) -> usize {
        let idle_ms = u64::try_from(idle_for.as_millis()).unwrap_or(u64::MAX);
        let cutoff_ms = tilo_clock::unix_now_ms().saturating_sub(idle_ms);
        let candidates = self.inner.workspaces.idle_keys(cutoff_ms);
        let mut evicted = 0_usize;
        for workspace in candidates {
            match self.hibernate(&workspace).await {
                Ok(true) => {
                    evicted = evicted.saturating_add(1);
                }
                Ok(false) => {}
                Err(error) => {
                    tracing::warn!(%workspace, %error, "failed to hibernate idle workspace");
                }
            }
        }
        if evicted > 0 {
            // Allow aborted Tokio tasks across worker threads to finish dropping
            // their captured `DirectSync` / `Reader` / `Replica` handles before
            // returning freed heap pages to the OS.
            tokio::time::sleep(Duration::from_millis(50)).await;
            tilo_peer_state::trim_process_caches();
            trim_allocator();
        }
        evicted
    }

    /// Transparently wake a hibernated workspace from disk, coalescing concurrent
    /// callers so disk open runs once.
    ///
    /// Returns `Ok(Some(state))` if resident or successfully woken, `Ok(None)` if
    /// the workspace is neither resident nor hibernated.
    pub(crate) async fn wake(
        &self,
        workspace: &str,
    ) -> Result<Option<Arc<AsyncMutex<HostedWorkspace>>>, String> {
        if let Some(state) = self.inner.workspaces.get(workspace) {
            return Ok(Some(state));
        }
        let Some(stub) = self.inner.hibernated.get(workspace) else {
            return Ok(None);
        };
        let (waiter, owner_tx) = {
            let mut inflight = self.inner.waking.inflight.lock_recover();
            let outcome = if let Some(state) = self.inner.workspaces.get(workspace) {
                Err(state)
            } else if let Some(rx) = inflight.get(workspace) {
                Ok((Some(rx.clone()), None))
            } else {
                let (tx, rx) = watch::channel(None);
                inflight.insert(workspace.to_owned(), rx);
                Ok((None, Some(tx)))
            };
            drop(inflight);
            match outcome {
                Ok(pair) => pair,
                Err(state) => return Ok(Some(state)),
            }
        };

        if let Some(mut rx) = waiter {
            let _ = rx.wait_for(Option::is_some).await;
            let outcome = rx.borrow().clone();
            return match outcome {
                Some(Ok(state)) => Ok(Some(state)),
                Some(Err(err)) => Err(err),
                None => Ok(self.inner.workspaces.get(workspace)),
            };
        }

        let Some(tx) = owner_tx else {
            return Ok(self.inner.workspaces.get(workspace));
        };

        let result = Box::pin(self.open_hibernated(stub)).await;
        let _ = tx.send_replace(Some(result.clone()));
        self.inner.waking.inflight.lock_recover().remove(workspace);
        result.map(Some)
    }

    async fn open_hibernated(
        &self,
        stub: HibernatedWorkspace,
    ) -> Result<Arc<AsyncMutex<HostedWorkspace>>, String> {
        let permit = Arc::clone(wake_semaphore())
            .acquire_owned()
            .await
            .map_err(|error| error.to_string())?;
        let path = stub.path;
        let device = self.device_keys();
        let mut hosted = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            HostedWorkspace::open(path, device.as_ref())
        })
        .await
        .map_err(|error| error.to_string())??;
        self.start_over_unsigned(&mut hosted);
        self.serve_direct(&hosted)?;
        self.bind(&hosted).await?;
        let name = hosted.workspace().to_owned();
        let reading = hosted.reading();
        let state = Arc::new(AsyncMutex::new(hosted));
        self.inner.readings.hold(&name, &state, reading);
        // Publish into resident map BEFORE removing from hibernated so no
        // concurrent caller observes the workspace as absent.
        self.inner
            .workspaces
            .insert(name.clone(), Arc::clone(&state));
        self.inner.hibernated.remove(&name);
        Ok(state)
    }

    /// Hook installed on [`tilo_peer_state::direct::Serving::waking`] so incoming
    /// peer connections transparently wake a hibernated workspace before
    /// `Serving::admitting` runs.
    #[cfg(not(target_arch = "wasm32"))]
    pub(super) fn waking_hook(
        slot: &Arc<std::sync::OnceLock<WeakWorkspaces>>,
    ) -> Arc<tilo_peer_state::direct::Waking> {
        let slot = Arc::clone(slot);
        Arc::new(move |workspace_id: WorkspaceId| {
            let slot = Arc::clone(&slot);
            Box::pin(async move {
                let workspaces = slot.get()?.upgrade()?;
                let name = workspace_id.to_string();
                if workspaces.wake(&name).await.ok().flatten().is_some() {
                    workspaces.inner.direct.link(workspace_id)
                } else {
                    None
                }
            })
        })
    }

    /// Start the periodic background idle-hibernation sweeper for this host.
    pub(crate) fn start_idle_hibernation(&self, idle_for: Duration) {
        let weak = self.downgrade();
        let interval = idle_for
            .checked_div(2)
            .unwrap_or(Duration::from_secs(30))
            .clamp(Duration::from_millis(250), Duration::from_secs(30));
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(interval);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            // Skip immediate tick at t=0.
            tick.tick().await;
            loop {
                tick.tick().await;
                let Some(workspaces) = weak.upgrade() else {
                    return;
                };
                if workspaces.stopped() {
                    return;
                }
                let evicted = workspaces.hibernate_idle(idle_for).await;
                if evicted > 0 {
                    tracing::debug!(
                        evicted,
                        resident = workspaces.resident_count(),
                        hibernated = workspaces.hibernated_count(),
                        "hibernated idle workspaces"
                    );
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use tilo_lock::MutexRecover as _;

    use crate::workspaces::fixtures::{admit_device, hosting_device, test_host as test_holder};

    async fn create_idle(workspaces: &super::Workspaces, name: &str) -> super::WorkspaceSummary {
        // The founding install can wake the workspace even after its records are
        // visible: it flushes them and then looks up the apps to make their roots.
        let (done, installed) = tokio::sync::oneshot::channel();
        *workspaces.inner.creating.founding_done.lock_recover() = Some(done);
        let created = workspaces.create(name).await.unwrap();
        tilo_test_env::within("the founding install finishes", installed)
            .await
            .unwrap();
        created
    }

    #[tokio::test]
    async fn hibernate_and_transparently_wake_preserves_metadata_and_state() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_holder(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();

        let created = create_idle(&workspaces, "Hibernation Test").await;
        let ws_id = created.workspace;
        let apps = workspaces
            .workspace(&ws_id)
            .await
            .unwrap()
            .lock()
            .await
            .apps_in_store()
            .unwrap();
        assert_eq!(workspaces.resident_count(), 1);
        assert_eq!(workspaces.hibernated_count(), 0);

        // Hibernate idle workspace to disk.
        let evicted = workspaces.hibernate_idle(Duration::ZERO).await;
        assert_eq!(evicted, 1);
        assert_eq!(workspaces.resident_count(), 0);
        assert_eq!(workspaces.hibernated_count(), 1);
        assert!(workspaces.is_hibernated(&ws_id));

        // Listing and IDs answer from the compact stub without waking.
        let listed = workspaces.list().await;
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].workspace, ws_id);
        assert_eq!(listed[0].name, "Hibernation Test");
        assert_eq!(workspaces.ids().await.len(), 1);
        assert_eq!(workspaces.resident_count(), 0);

        // First access transparently wakes the workspace from disk.
        let state = workspaces.workspace(&ws_id).await.unwrap();
        assert_eq!(state.lock().await.name(), "Hibernation Test");
        assert_eq!(state.lock().await.apps_in_store().unwrap(), apps);
        assert_eq!(workspaces.resident_count(), 1);
        assert_eq!(workspaces.hibernated_count(), 0);
        assert!(!workspaces.is_hibernated(&ws_id));
    }

    /// A stranger's call is answered as one for a workspace this device does not have, and
    /// wakes nothing: the summary the sleeping workspace keeps refuses it alone.
    #[tokio::test]
    async fn a_strangers_call_is_refused_as_missing_and_wakes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_holder(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        let made = create_idle(&workspaces, "Sleeping").await;
        assert_eq!(workspaces.hibernate_idle(Duration::ZERO).await, 1);

        let refused = workspaces
            .delete(&made.workspace, [0x44; 32], None)
            .await
            .unwrap_err();
        assert_eq!(refused, "this device does not have that workspace");
        assert!(
            workspaces.is_hibernated(&made.workspace) && workspaces.resident_count() == 0,
            "a stranger's call opens nothing"
        );
        server.shutdown().await;
    }

    /// A member who is not the owner wakes the sleeping workspace, and its governance refuses
    /// the call there, as a workspace this device does not have is refused: whoever is not its
    /// owner learns nothing its summary did not say.
    #[tokio::test]
    async fn a_member_who_is_not_its_owner_is_refused_after_the_wake() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_holder(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        let made = create_idle(&workspaces, "Sleeping").await;
        let (_, member) = admit_device(&workspaces, &made.workspace, &cert, 7).await;
        assert_eq!(workspaces.hibernate_idle(Duration::ZERO).await, 1);
        assert!(workspaces.is_hibernated(&made.workspace));

        let refused = workspaces
            .delete(&made.workspace, member.user_public_key, None)
            .await
            .expect_err("a member who is not the owner deletes nothing");
        assert_eq!(
            refused, "this device does not have that workspace",
            "denied equals missing, also for a member who is not its owner"
        );
        assert!(
            !workspaces.is_hibernated(&made.workspace),
            "its member's call woke it, and its governance refused there"
        );
        assert!(
            workspaces.summary(&made.workspace).await.is_ok(),
            "the workspace stays as it was"
        );
        assert_eq!(
            workspaces
                .delete(&made.workspace, member.user_public_key, None)
                .await
                .unwrap_err(),
            refused,
            "awake or woken, one decision answers"
        );
        server.shutdown().await;
    }

    /// Its owner's call deletes a sleeping workspace: the call wakes it, and its governance
    /// names them, so it goes as one awake does.
    #[tokio::test]
    async fn its_owners_call_deletes_a_sleeping_workspace() {
        let dir = tempfile::tempdir().unwrap();
        let (key, cert) = hosting_device();
        let server = test_holder(dir.path(), &key, &cert).await;
        let workspaces = server.workspaces().clone();
        let made = create_idle(&workspaces, "Sleeping").await;
        assert_eq!(workspaces.hibernate_idle(Duration::ZERO).await, 1);
        assert!(workspaces.is_hibernated(&made.workspace));

        workspaces
            .delete(&made.workspace, workspaces.device_person(), None)
            .await
            .expect("its owner deletes it while it sleeps");
        assert!(workspaces.deleted(made.workspace_id));
        server.shutdown().await;
        drop(workspaces);

        let reopened = test_holder(dir.path(), &key, &cert).await;
        assert!(reopened.workspaces().deleted(made.workspace_id));
        assert!(
            reopened
                .workspaces()
                .summary(&made.workspace)
                .await
                .is_err()
        );
        reopened.shutdown().await;
    }
}
