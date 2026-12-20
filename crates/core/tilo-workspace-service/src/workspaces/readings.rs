//! A hosted workspace as it is read without holding its lock: the replica
//! every change is made in, the workspace's name, the keys of the device it
//! is held on and the invitations its join log and its entry's addresses left
//! it. A workspace's lock is kept across a commit's writes, so every read that
//! can answer from this copy alone reads it here. Nothing waits for keys under
//! the lock: a write or read that needs a group's keys lets the lock go while
//! the key service opens the group or settles its access, and does its work
//! again after.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use tilo_lock::{MutexRecover as _, RwLockRecover as _};
use tilo_server_protocol::WorkspaceId;

use tilo_peer_state::direct::Replica;

use super::collaboration::CollaborationError;
use super::{DeviceKeys, HostedWorkspace, StatePeer, Workspaces};

/// What a hosted workspace is read through without its lock.
#[derive(Clone)]
pub(super) struct Reading {
    pub(super) replica: Replica,
    pub(super) workspace: String,
    /// The keys a sealed document is opened with; a build that opens none
    /// reads only what is in the clear.
    pub(super) device: Option<DeviceKeys>,
    /// The invitations the workspace honours, as its last write left them.
    pub(super) invitations: Invitations,
    /// Whether the workspace is a member copy, read as this device's member.
    pub(super) member: bool,
    /// The workspace's one store, read a command at a time: what a record's reads answer from
    /// while the workspace's lock is held by a write waiting on a key or a link.
    pub(super) store: std::sync::Arc<super::shared_store::SharedStore>,
    /// Where that store keeps the files of the documents it leaves memory.
    pub(super) root: std::path::PathBuf,
    /// The workspace as its document described it last, by that document's heads: what every
    /// command an app sends is admitted against, built again only once the document changes.
    #[cfg_attr(
        not(feature = "apps"),
        expect(
            dead_code,
            reason = "read by a workspace's authority when it serves apps"
        )
    )]
    described: Arc<std::sync::Mutex<Option<Described>>>,
}

/// A workspace's description, and the heads of the document and the apps it was built from.
#[cfg_attr(
    not(feature = "apps"),
    expect(
        dead_code,
        reason = "built and read by a workspace's authority when it serves apps"
    )
)]
struct Described {
    heads: Option<Vec<automerge::ChangeHash>>,
    /// The apps the copy read the workspace running, which its description's rights name and
    /// which change without the document's heads moving.
    apps: Arc<tilo_peer_state::WorkspaceApps>,
    workspace: Option<Arc<tilo_desktop_model::Workspace>>,
}

/// What a workspace's join log and entry say of the invitations it issued,
/// kept beside the workspace: a page reading an invitation reads a card here,
/// at once, however long the workspace's lock stays taken.
/// A workspace this service holds, as [`Workspaces::copy_now`] reads it.
#[derive(Clone)]
pub struct HeldCopy {
    /// Kept as a member copy, not hosted here.
    pub member: bool,
    /// The name its governance gives it.
    pub name: String,
    /// Its replica, as every reader shares it until its next change.
    pub peer: Arc<StatePeer>,
}

impl HeldCopy {
    fn of(reading: &Reading) -> Self {
        let peer = reading.replica.snapshot();
        Self {
            member: reading.member,
            name: peer.governance().workspace_name().unwrap_or_default(),
            peer,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct Invitations(Arc<std::sync::Mutex<Arc<Issued>>>);

/// The invitations a workspace issued, as [`Invitations`] answers them.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) struct Issued {
    /// Every invitation its join log keeps, by id: whether someone took it
    /// back.
    pub(super) offered: BTreeMap<[u8; 32], bool>,
    /// The invitations someone redeemed.
    pub(super) redeemed: BTreeSet<[u8; 32]>,
    /// The invitations sent to an address at its entry.
    pub(super) mailed: BTreeSet<[u8; 32]>,
    /// The owner invitations still redeemable, by the person each names, with the name each gives
    /// them.
    pub(super) owner_invitations: BTreeMap<[u8; 32], Option<String>>,
}

impl Issued {
    /// What the join log says of the invitation `invite_id`
    /// ([`crate::join_log::Offer`]).
    pub(super) fn offer(&self, invite_id: [u8; 32]) -> crate::join_log::Offer {
        crate::join_log::Offer::of(
            self.offered.get(&invite_id).copied(),
            self.redeemed.contains(&invite_id),
        )
    }

    /// Whether the invitation `invite_id` was sent to an address left at the
    /// workspace's entry.
    pub(super) fn mailed(&self, invite_id: [u8; 32]) -> bool {
        self.mailed.contains(&invite_id)
    }
}

impl Invitations {
    /// What the workspace's last write left of its invitations.
    pub(super) fn now(&self) -> Arc<Issued> {
        Arc::clone(&self.0.lock_recover())
    }

    /// Keep `change` made to what the workspace's invitations are: the
    /// workspace writes it under its lock, so a page reading a card always
    /// sees what it last answered for.
    pub(super) fn change(&self, change: impl FnOnce(&mut Issued)) {
        let mut kept = self.0.lock_recover();
        let mut next = Issued::clone(&kept);
        change(&mut next);
        *kept = Arc::new(next);
    }
}

type Listed = std::sync::Weak<tokio::sync::Mutex<HostedWorkspace>>;

/// The [`Reading`] of each workspace hosted here, kept from the moment it is kept. A read of a
/// session's own reads only this: such a read often waits with its whole thread, and a task of
/// that thread queued for a workspace's lock, or for the registry's, would be handed the lock's
/// next turn and never be polled to take it.
pub(super) struct Readings(
    pub(super) std::sync::RwLock<HashMap<WorkspaceId, (Listed, Reading)>>,
    /// Moves whenever a workspace is held here that was not before, or is hosted here that was
    /// held as a member copy before.
    tokio::sync::watch::Sender<u64>,
);

impl Default for Readings {
    fn default() -> Self {
        Self(
            std::sync::RwLock::default(),
            tokio::sync::watch::Sender::new(0),
        )
    }
}

impl Readings {
    pub(super) fn keep(
        &self,
        workspace: WorkspaceId,
        hosted: &std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
        reading: Reading,
    ) {
        let member = reading.member;
        let mut known = self.0.write_recover();
        known.retain(|_, (of, _)| of.strong_count() > 0);
        // A member copy handed over in place becomes one this device hosts: what waits on this
        // device serving the workspace hears it then, not at the next workspace taken in.
        let of = Arc::downgrade(hosted);
        let moved = known
            .insert(workspace, (of.clone(), reading))
            .is_none_or(|(old, before)| !old.ptr_eq(&of) || (before.member && !member));
        drop(known);
        if moved {
            self.1.send_modify(|holds| *holds = holds.wrapping_add(1));
        }
    }

    /// What moves whenever a workspace is held here that was not before, or is hosted here that
    /// was held as a member copy before.
    pub(crate) fn holds(&self) -> tokio::sync::watch::Receiver<u64> {
        self.1.subscribe()
    }

    /// Read `hosted`, kept here as `workspace`, from now on.
    pub(super) fn hold(
        &self,
        workspace: &str,
        hosted: &std::sync::Arc<tokio::sync::Mutex<HostedWorkspace>>,
        reading: Reading,
    ) {
        if let Some(workspace) = WorkspaceId::parse(workspace) {
            self.keep(workspace, hosted, reading);
        }
    }

    /// Read `workspace` no more: it is not held here.
    pub(super) fn forget(&self, workspace: &str) {
        if let Some(workspace) = WorkspaceId::parse(workspace) {
            self.0.write_recover().remove(&workspace);
            // Even a copy withdrawn before its first publication has waiters.
            self.1.send_modify(|holds| *holds = holds.wrapping_add(1));
        }
    }

    /// What `workspace`, held here, is read through.
    pub(super) fn held(&self, workspace: &str) -> Option<Reading> {
        let (of, reading) = self
            .0
            .read_recover()
            .get(&WorkspaceId::parse(workspace)?)?
            .clone();
        (of.strong_count() > 0).then_some(reading)
    }

    /// The workspaces held here, by their ids.
    /// Every workspace held now, with what it is read through.
    fn all(&self) -> Vec<(WorkspaceId, Reading)> {
        self.0
            .read_recover()
            .iter()
            .filter(|(_, (of, _))| of.strong_count() > 0)
            .map(|(workspace, (_, reading))| (*workspace, reading.clone()))
            .collect()
    }

    pub(crate) fn workspaces(&self) -> Vec<String> {
        self.0
            .read_recover()
            .iter()
            .filter(|(_, (of, _))| of.strong_count() > 0)
            .map(|(workspace, _)| workspace.to_string())
            .collect()
    }
}

impl HostedWorkspace {
    /// What this workspace is read through without its lock.
    pub(super) fn reading(&self) -> Reading {
        Reading {
            replica: self.peer.clone(),
            workspace: self.workspace().to_owned(),
            device: self.device.clone(),
            invitations: self.invitations.clone(),
            member: self.member.is_some(),
            store: self.resources.shared(),
            root: self.resources.root().to_path_buf(),
            described: Arc::default(),
        }
    }
}

impl Reading {
    /// The workspace `id` as its document describes it now ([`super::describe`]). Its document's
    /// heads are read under the replica's lock; the description is built again only when they
    /// or the apps the copy read it running moved, from the replica borrowed, never a copy of it.
    #[cfg_attr(
        not(feature = "apps"),
        expect(
            dead_code,
            reason = "read by a workspace's authority when it serves apps"
        )
    )]
    fn described(&self, id: WorkspaceId) -> Option<Arc<tilo_desktop_model::Workspace>> {
        self.replica.read(|peer| {
            let heads = peer.workspace_heads();
            let apps = peer.apps();
            let mut described = self.described.lock_recover();
            if let Some(kept) = described
                .as_ref()
                .filter(|kept| kept.heads == heads && Arc::ptr_eq(&kept.apps, &apps))
            {
                return kept.workspace.clone();
            }
            let name = peer.governance().workspace_name().unwrap_or_default();
            let workspace = super::describe(id, &name, peer).map(Arc::new);
            *described = Some(Described {
                heads,
                apps,
                workspace: workspace.clone(),
            });
            workspace
        })
    }

    /// The store's document `doc`, saved as the store holds it now, read without the workspace's
    /// lock: from memory, or from the file it kept. `None` for a document the store placed none
    /// by.
    pub(super) fn document(&self, doc: &str) -> Option<Vec<u8>> {
        super::resources::kept_document(&self.store, &self.root, doc)
    }

    /// The store's content document of `app`'s record `record`, saved as the store holds it,
    /// read without the workspace's lock. `None` for a record the store holds nothing of.
    pub(super) fn record(
        &self,
        surfaces: &collab_types::app_surface::Surfaces,
        app: &str,
        record: &str,
    ) -> Option<Vec<u8>> {
        super::resources::kept_record(&self.store, surfaces, app, record)
    }

    /// The indexed fields of `app`'s record `record`, read without the workspace's lock. `None`
    /// for a record the store holds nothing of.
    pub(super) fn fields(
        &self,
        surfaces: &collab_types::app_surface::Surfaces,
        app: &str,
        record: &str,
        device: super::resources::DeviceReader,
    ) -> Option<serde_json::Map<String, serde_json::Value>> {
        super::resources::kept_fields(&self.store, surfaces, app, record, device)
    }

    /// The store's document that holds `app`'s record `record` now, read without the workspace's
    /// lock. `None` for a record the store holds nothing of.
    pub(super) fn holder(
        &self,
        surfaces: &collab_types::app_surface::Surfaces,
        app: &str,
        record: &str,
    ) -> Option<String> {
        super::resources::kept_holder(&self.store, surfaces, app, record)
    }

    /// The store, a command at a time, without the workspace's lock. Its lock's waits and
    /// holds are said as the caller's.
    #[track_caller]
    pub(super) fn store(&self) -> super::shared_store::StoreGuard<'_> {
        self.store.lock()
    }

    /// Every resource of the store that `query` finds, page after page, by id with what the
    /// index holds of it: read one command at a time, without the workspace's lock.
    pub(super) fn found(
        &self,
        mut query: collab_types::store::Query,
    ) -> Vec<(String, collab_types::store::Indexed)> {
        let mut found = Vec::new();
        {
            let store = self.store();
            loop {
                let page = store.query(&query, &|_| true);
                found.extend(page.resources);
                match page.next {
                    Some(next) => query.after = Some(next),
                    None => break,
                }
            }
            drop(store);
        }
        found
    }
}

impl Workspaces {
    /// Identity only, without keeping a copy awake. Compare across coalesced
    /// holds notifications to detect a replacement under the same name.
    pub fn search_copies(&self) -> BTreeMap<String, impl PartialEq + use<>> {
        struct CopyId(Listed, bool);
        impl PartialEq for CopyId {
            fn eq(&self, other: &Self) -> bool {
                self.0.ptr_eq(&other.0) && self.1 == other.1
            }
        }
        self.inner
            .readings
            .0
            .read_recover()
            .iter()
            .filter(|(_, (of, _))| of.strong_count() > 0)
            .map(|(id, (of, reading))| (id.to_string(), CopyId(of.clone(), reading.member)))
            .collect()
    }

    /// `hosted`, opened here as `workspace`, read from now on: what every copy taken up here
    /// goes through before [`Self::keep_held`] keeps it among the workspaces this service holds.
    pub(super) fn read_held(
        &self,
        workspace: &str,
        hosted: HostedWorkspace,
    ) -> Arc<tokio::sync::Mutex<HostedWorkspace>> {
        let reading = hosted.reading();
        let state = Arc::new(tokio::sync::Mutex::new(hosted));
        self.inner.readings.hold(workspace, &state, reading);
        state
    }

    /// Keep `state`, [`Self::read_held`] as `workspace`, among the workspaces this service holds.
    #[allow(
        clippy::unused_async,
        reason = "preserves async signature across workspace setup callers"
    )]
    pub(super) async fn keep_held(
        &self,
        workspace: &str,
        state: &Arc<tokio::sync::Mutex<HostedWorkspace>>,
    ) {
        self.inner
            .workspaces
            .insert(workspace.to_owned(), Arc::clone(state));
        // Whoever waits for this workspace to be held hears it only once it is: the map is what
        // every call in the workspace is admitted against.
        self.inner
            .kept_workspaces
            .send_modify(|kept| *kept = kept.wrapping_add(1));
        self.take_part_in_keys(workspace);
    }

    /// What `workspace` is read through: its store and its copy, a command or a read at a time.
    /// No lock of the workspace is taken, and none is waited for: a workspace that is held but
    /// has not kept its reading yet is one still opening, and this waits for that reading —
    /// published before the open answers — rather than for the workspace.
    ///
    /// # Errors
    ///
    /// This host holds no such workspace.
    pub(super) async fn reading_now(&self, workspace: &str) -> Result<Reading, CollaborationError> {
        if let Some(reading) = self.inner.readings.held(workspace) {
            self.inner.workspaces.touch(workspace);
            return Ok(reading);
        }
        let mut kept = self.inner.readings.holds();
        let mut stops = self.stops_changed();
        let missing = || CollaborationError::new(self.missing_or_closed(workspace));
        // A hibernated copy is opened by the existing single-flight wake path.
        // Never join another incarnation of the same workspace while waiting.
        let state = self
            .wake(workspace)
            .await
            .map_err(|why| CollaborationError::new(Self::did_not_open(workspace, &why)))?
            .ok_or_else(missing)?;
        let id = WorkspaceId::parse(workspace).ok_or_else(missing)?;
        let expected = Arc::downgrade(&state);
        drop(state);
        loop {
            if self.stopped() {
                return Err(CollaborationError::new(super::stopped_before_held()));
            }
            let reading = self.inner.readings.0.read_recover().get(&id).cloned();
            let current = self
                .inner
                .workspaces
                .get_passive(workspace)
                .ok_or_else(missing)?;
            if !expected.ptr_eq(&Arc::downgrade(&current)) {
                return Err(missing());
            }
            drop(current);
            if let Some((owner, reading)) = reading {
                return owner
                    .ptr_eq(&expected)
                    .then_some(reading)
                    .ok_or_else(missing);
            }
            tokio::select! {
                changed = kept.changed() => changed.map_err(|_| missing())?,
                _ = stops.changed() => return Err(CollaborationError::new(super::stopped_before_held())),
            }
        }
    }

    /// What the workspace `workspace` hosted here is read through without
    /// its lock; `None` for a workspace not hosted here. Only the first read
    /// of a workspace opened here waits for its lock.
    /// `workspace` as this service holds it now, read without waiting on it: a caller on the
    /// runtime that serves the workspaces waits on nothing that runtime has to run. A wait on the
    /// workspace's lock from there waits on itself when a task of that runtime holds the lock.
    /// `None` for a workspace not held here.
    #[must_use]
    pub fn copy_now(&self, workspace: WorkspaceId) -> Option<HeldCopy> {
        self.inner
            .readings
            .held(&workspace.to_string())
            .map(|reading| HeldCopy::of(&reading))
    }

    /// The certificate `workspace`'s copy here verified for `device` against its person's root,
    /// and not revoked: whose device it is, as the workspace proves it. `None` for a workspace
    /// not held here, or a device it proves nothing of.
    #[must_use]
    pub fn device_in(
        &self,
        workspace: &str,
        device: &[u8; 32],
    ) -> Option<tilo_user_identity::DeviceCert> {
        self.copy_now(WorkspaceId::parse(workspace)?)?
            .peer
            .verified_device(device)
    }

    /// Every workspace this service holds now, read as [`Self::copy_now`] reads one.
    #[must_use]
    pub fn copies_now(&self) -> Vec<(WorkspaceId, HeldCopy)> {
        self.inner
            .readings
            .all()
            .into_iter()
            .map(|(workspace, reading)| (workspace, HeldCopy::of(&reading)))
            .collect()
    }

    /// What the workspace `workspace` is read through, by its id spelled out: [`Self::reading`]
    /// for the callers that hold the id as the command names it.
    pub(super) async fn reading_of(&self, workspace: &str) -> Option<Reading> {
        self.reading(WorkspaceId::parse(workspace)?).await
    }

    pub(super) async fn reading(&self, workspace: WorkspaceId) -> Option<Reading> {
        self.reading_now(&workspace.to_string()).await.ok()
    }

    /// Keep what `workspace`, held here, is read through without its lock: a
    /// page's first read of it then needs no turn at the workspace's own.
    pub(super) async fn keep_reading(&self, workspace: &Arc<tokio::sync::Mutex<HostedWorkspace>>) {
        let held = workspace.lock().await;
        let (workspace_id, reading) = (held.workspace_id(), held.reading());
        let (name, peer) = (held.workspace().to_owned(), held.peer().clone());
        drop(held);
        self.inner.readings.keep(workspace_id, workspace, reading);
        #[cfg(not(target_arch = "wasm32"))]
        // The device's key service settles a workspace's group from the governance this keeps:
        // a pass that ran before this point read no workspace here, and a record waiting for
        // its keys would wait for another pass. It is told the workspace reads now, which wakes
        // the pass that reads it again.
        if let Some(sink) = self
            .inner
            .host
            .channels
            .as_ref()
            .and_then(|channels| channels.sink.as_ref())
        {
            sink.settled(&name, peer);
        }
    }

    /// `answer` of the governance of the workspace `workspace` hosted here,
    /// as its replica holds it now; `None` for a workspace not hosted here.
    pub async fn governing<T>(
        &self,
        workspace: WorkspaceId,
        answer: impl FnOnce(&Governance<'_>) -> T,
    ) -> Option<T> {
        let reading = self.reading(workspace).await?;
        Some(reading.replica.read(|peer| {
            answer(&Governance {
                peer,
                #[cfg(feature = "agents")]
                workspace: &reading.workspace,
            })
        }))
    }

    /// The device of `person`'s own that `workspace`, kept here, admits now and certified most
    /// recently, besides `not` and any device this host placed ([`Self::placed_here`]).
    /// `None` for a workspace not kept here, or a person it admits on no device of their own.
    ///
    /// A device of a person's own is one their root or another device of theirs certified: one
    /// the workspace lists as another's delegate speaks for nobody here.
    pub async fn newest_device_of(
        &self,
        workspace: WorkspaceId,
        person: &[u8; 32],
        not: Option<[u8; 32]>,
    ) -> Option<[u8; 32]> {
        let now = tilo_clock::wall();
        let now_ns = tilo_clock::unix_now_ns();
        self.governing(workspace, |governance| {
            let peer = governance.peer;
            let listed = peer.governance();
            peer.certificates()
                .iter()
                .filter(|cert| &cert.user_public_key == person)
                .filter(|cert| listed.listed_delegate(&cert.device_public_key).is_none())
                .filter(|cert| Some(cert.device_public_key) != not)
                .filter(|cert| !self.placed_here(&cert.device_public_key, now_ns))
                .filter(|cert| peer.permissions(cert.device_public_key, now).is_ok())
                .max_by_key(|cert| cert.issued_at_ns)
                .map(|cert| cert.device_public_key)
        })
        .await
        .flatten()
    }
}

/// A hosted workspace's governance as its replica holds it now: what every
/// decision of who reads what is made against.
pub struct Governance<'a> {
    pub peer: &'a StatePeer,
    /// The workspace's name, which only the views pages read ask for.
    #[cfg(feature = "agents")]
    pub workspace: &'a str,
}

/// What the broker admits an app's connection and checks its calls by: the workspaces this
/// service holds, each as its copy here describes it, read without waiting on any workspace's
/// lock.
#[cfg(feature = "apps")]
impl tilo_broker_core::services::WorkspaceAuthority for Workspaces {
    /// The revocations the workspace's copy here holds: what an agent's key and a saved
    /// shortcut's signer are checked against here.
    fn workspace_revocations(&self, workspace: &str) -> Option<tilo_user_identity::RevocationList> {
        let peer = self.copy_now(WorkspaceId::parse(workspace)?)?.peer;
        let mut revocations = tilo_user_identity::RevocationList::new();
        for entry in peer.revocations() {
            revocations.insert(entry).ok()?;
        }
        Some(revocations)
    }

    /// The certificate the workspace's copy here verified for `device` against its person's root:
    /// whose device ran a call, as a run names it.
    fn verified_device(
        &self,
        workspace: &str,
        device: &[u8; 32],
    ) -> Option<tilo_user_identity::DeviceCert> {
        self.device_in(workspace, device)
    }

    /// The registries the workspace's copy here records: what a moderation request's destination
    /// is checked against here.
    fn package_registries(&self, workspace: &str) -> Option<serde_json::Value> {
        let peer = self.copy_now(WorkspaceId::parse(workspace)?)?.peer;
        Some(serde_json::json!({
            "registries": Self::registries_read(peer.governance().package_registries())
        }))
    }

    /// The work kept done in the workspace's copy here: what counts a shortcut's triggered runs
    /// here.
    fn done_under(&self, workspace: &str, prefix: &str) -> Vec<serde_json::Value> {
        tilo_failure::ignored!(
            "a name that is no workspace id names no workspace held here, nor work done in one",
            WorkspaceId::parse(workspace)
        )
        .and_then(|id| self.copy_now(id))
        .map(|copy| {
            copy.peer
                .workspace()
                .done_under(prefix)
                .into_values()
                .map(|done| done.answer)
                .collect()
        })
        .unwrap_or_default()
    }

    /// The records of `app` the workspace's copy here holds: a joining device holds what the
    /// workspace replayed to it before any window of the app ran, and a restarted one what it
    /// kept.
    fn app_records(&self, workspace: &str, app: &str) -> Vec<String> {
        tilo_failure::ignored!(
            "a name that is no workspace id names no workspace kept here, nor records of one",
            WorkspaceId::parse(workspace)
        )
        .and_then(|id| self.copy_now(id))
        .map(|copy| {
            copy.peer
                .records()
                .into_iter()
                .filter(|(of, _)| of == app)
                .map(|(_, record)| record)
                .collect()
        })
        .unwrap_or_default()
    }

    /// Every workspace held here, as one tree: the ones served from here first, then the ones it
    /// takes part in.
    fn with_tree(&self, read: &mut dyn FnMut(&tilo_desktop_model::Layout)) -> Result<(), String> {
        let tree = tilo_desktop_model::Layout {
            workspaces: self.workspaces_now(),
            ..tilo_desktop_model::Layout::default()
        };
        read(&tree);
        Ok(())
    }

    /// Only the requested workspace is read, as it was built last unless its document changed.
    fn with_workspace(
        &self,
        workspace: &str,
        read: &mut dyn FnMut(Option<&tilo_desktop_model::Workspace>),
    ) -> Result<(), String> {
        let held = WorkspaceId::parse(workspace)
            .and_then(|id| self.inner.readings.held(workspace)?.described(id))
            .filter(|held| held.id().to_string() == workspace);
        read(held.as_deref());
        Ok(())
    }

    /// Every write the broker's checks read here is announced: a workspace's governance by its
    /// owner as it publishes it, a member copy's as it is taken in, a workspace let go of as it
    /// goes, and the device fleet and identity registry by their stores. The broker re-checks on
    /// those and on the expiries it registers, never on a clock: one that re-checked every second
    /// told every window open here that its workspace's members moved, and each read them again.
    fn announces_policy_changes(&self) -> bool {
        true
    }
}

impl Workspaces {
    /// The workspaces held here, each as its copy describes it: the ones served from here first,
    /// then the ones it takes part in.
    #[must_use]
    pub fn workspaces_now(&self) -> Vec<tilo_desktop_model::Workspace> {
        let mut copies = self.copies_now();
        copies.sort_by_key(|(_, copy)| copy.member);
        copies
            .into_iter()
            .filter_map(|(workspace, copy)| super::describe(workspace, &copy.name, &copy.peer))
            .collect()
    }

    /// One workspace as [`Self::workspaces_now`] describes it, built alone.
    #[must_use]
    pub fn workspace_now(&self, workspace: WorkspaceId) -> Option<tilo_desktop_model::Workspace> {
        let copy = self.copy_now(workspace)?;
        super::describe(workspace, &copy.name, &copy.peer)
    }
}
