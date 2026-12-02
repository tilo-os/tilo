//! A workspace's kept records, for a service the host process embeds.
//!
//! A page asks the host to run an app action on a record nobody has open.
//! The service answering it (the app action server) must read the record as
//! the host keeps it and write the action's change the way a device writes
//! one: kept at the device's store and carried to every device on the
//! workspace's link. [`WorkspaceDocuments`] is that boundary, without a network hop:
//!
//! - [`WorkspaceDocuments::retained`] is what a device that links is replayed:
//!   each channel's governance, then every kept write of the workspace, as the
//!   signed bodies they carry with their authors;
//! - [`WorkspaceDocuments::commit`] keeps and carries one signed body this
//!   host's own device wrote.
//!
//! The host signs as itself; a device opening the frame checks the signature
//! against its author, as for any device.

#[cfg(not(target_arch = "wasm32"))]
use crate::registry::WorkspaceRegistry;
#[cfg(not(target_arch = "wasm32"))]
use neighbour_wire::NeighbourMsg;
#[cfg(not(target_arch = "wasm32"))]
use tilo_server_protocol::WorkspaceId;

#[cfg(not(target_arch = "wasm32"))]
/// One kept body of a workspace, as its author signed it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RetainedBody {
    /// The device that signed it.
    pub author: [u8; 32],
    /// The encoded signed message.
    pub body: Vec<u8>,
}

#[cfg(not(target_arch = "wasm32"))]
/// One signed body this host's own device wrote, to keep and carry.
#[derive(Clone, Debug)]
pub struct HostCommit {
    /// The encoded signed message.
    pub body: Vec<u8>,
}

/// What a device's own roles read and write its workspaces' documents through, shared with
/// every process that holds documents for them: the service implements it here, and a page
/// implements it over its replicated copy.
pub use tilo_peer_state::workspace_documents::{
    DeviceWrites, DocumentPort, DocumentRead, DocumentServed, DocumentServing, DocumentWrite,
};

#[cfg(not(target_arch = "wasm32"))]
/// In-process access to the workspaces this server keeps.
#[derive(Clone)]
pub struct WorkspaceDocuments {
    workspaces: WorkspaceRegistry,
    store: std::sync::Arc<tilo_peer_state::store::Store>,
    direct: tilo_peer_state::direct::Serving,
    device: [u8; 32],
    user: [u8; 32],
    signing_key: ed25519_dalek::SigningKey,
}

#[cfg(not(target_arch = "wasm32"))]
impl WorkspaceDocuments {
    pub(crate) const fn new(
        workspaces: WorkspaceRegistry,
        store: std::sync::Arc<tilo_peer_state::store::Store>,
        direct: tilo_peer_state::direct::Serving,
        device: [u8; 32],
        user: [u8; 32],
        signing_key: ed25519_dalek::SigningKey,
    ) -> Self {
        Self {
            workspaces,
            store,
            direct,
            device,
            user,
            signing_key,
        }
    }

    /// This host's device key: the author of what [`Self::commit`] keeps.
    #[must_use]
    pub const fn device(&self) -> [u8; 32] {
        self.device
    }

    /// The user root this host chains to.
    #[must_use]
    pub const fn user_public_key(&self) -> [u8; 32] {
        self.user
    }

    /// The key [`HostCommit`] bodies must be signed with.
    #[must_use]
    pub const fn signing_key(&self) -> &ed25519_dalek::SigningKey {
        &self.signing_key
    }

    /// Every kept body of `workspace_id`: each channel's governance and each
    /// change to the workspace's own state, in the order they were kept, then
    /// every kept write, in the store's order.
    ///
    /// # Errors
    ///
    /// `workspace_id` is not a workspace this host keeps, or a kept frame
    /// could not be read back.
    pub async fn retained(&self, workspace_id: WorkspaceId) -> Result<Vec<RetainedBody>, String> {
        self.retained_since(workspace_id, &[]).await
    }

    /// Every channel's governance and change to the workspace's own state `workspace_id`'s store
    /// keeps, as [`Self::retained`], then only the writes kept after `cursors`, in the store's
    /// order: what a copy that took in every write up to `cursors` has yet to take in. A line
    /// the store retired past its cursor (a checkpoint covers what it held) is read again from
    /// the earliest frame the store keeps of it.
    ///
    /// # Errors
    ///
    /// As [`Self::retained`].
    pub async fn retained_since(
        &self,
        workspace_id: WorkspaceId,
        cursors: &[tilo_peer_state::store::Cursor],
    ) -> Result<Vec<RetainedBody>, String> {
        // A workspace this host does not keep has nothing to replay, and a
        // caller must be able to tell that from a workspace that is here and
        // holds nothing yet. The registry is what keeps: a member copy this
        // device holds syncs with the device serving it, and is no less kept
        // for having no link of its own. The registry is let go before the
        // store is read.
        let kept = self.workspaces.lock().await.contains_key(&workspace_id);
        if !kept {
            return Err("the workspace is not hosted here".into());
        }
        let mut bodies = Vec::new();
        for (author, message) in self.store.channels(workspace_id) {
            bodies.push(body_of(author, &message)?);
        }
        let mut cursors = cursors.to_vec();
        loop {
            let replay = self
                .store
                .replay(
                    workspace_id,
                    &cursors,
                    tilo_peer_state::store::Budget::default(),
                )
                .map_err(|error| error.to_string())?;
            if !replay.floors.is_empty() {
                cursors.retain(|cursor| {
                    !replay
                        .floors
                        .iter()
                        .any(|floor| floor.lineage == cursor.lineage)
                });
                continue;
            }
            tilo_peer_state::store::advance(&mut cursors, &replay.frames);
            for message in &replay.frames {
                let author = tilo_peer_state::store::author_of(message).unwrap_or_default();
                bodies.push(body_of(author, message)?);
            }
            if !replay.more {
                return Ok(bodies);
            }
        }
    }

    /// The frames `workspace_id`'s store keeps after `cursors`, each with its author, in the
    /// order the store kept them: what a copy that took in everything up to `cursors` has yet to
    /// take in. A line the store retired past its cursor (a checkpoint covers what it held) is
    /// read again from the earliest frame the store keeps of it.
    ///
    /// # Errors
    ///
    /// The workspace is not kept here, or a kept frame does not read back.
    pub async fn retained_after(
        &self,
        workspace_id: WorkspaceId,
        cursors: &[tilo_peer_state::store::Cursor],
    ) -> Result<Vec<([u8; 32], NeighbourMsg)>, String> {
        let kept = self.workspaces.lock().await.contains_key(&workspace_id);
        if !kept {
            return Err("the workspace is not hosted here".into());
        }
        let mut cursors = cursors.to_vec();
        let mut frames = Vec::new();
        loop {
            let replay = self
                .store
                .replay(
                    workspace_id,
                    &cursors,
                    tilo_peer_state::store::Budget::default(),
                )
                .map_err(|error| error.to_string())?;
            if !replay.floors.is_empty() {
                cursors.retain(|cursor| {
                    !replay
                        .floors
                        .iter()
                        .any(|floor| floor.lineage == cursor.lineage)
                });
                continue;
            }
            tilo_peer_state::store::advance(&mut cursors, &replay.frames);
            frames.extend(replay.frames.into_iter().map(|message| {
                (
                    tilo_peer_state::store::author_of(&message).unwrap_or_default(),
                    message,
                )
            }));
            if !replay.more {
                return Ok(frames);
            }
        }
    }

    /// The kept bodies of `workspace_id` after `cursors`, as [`Self::retained_since`] once the
    /// writes this host made are durable: the store is durable when it answers, so this is the
    /// same read.
    ///
    /// # Errors
    ///
    /// As [`Self::retained`].
    pub(crate) async fn retained_settled(
        &self,
        workspace_id: WorkspaceId,
        cursors: &[tilo_peer_state::store::Cursor],
    ) -> Result<Vec<RetainedBody>, String> {
        self.retained_since(workspace_id, cursors).await
    }

    /// The kept bodies of `channel`, one record's route, up to `max_bytes` of them.
    ///
    /// # Errors
    ///
    /// As [`Self::retained`].
    #[cfg(feature = "agents")]
    pub async fn view_channel(
        &self,
        workspace: WorkspaceId,
        channel: [u8; 32],
        max_bytes: usize,
    ) -> Result<Vec<RetainedBody>, String> {
        let mut bytes = 0_usize;
        let mut kept = Vec::new();
        for retained in self.retained(workspace).await? {
            let Ok(message) = NeighbourMsg::decode(&retained.body) else {
                continue;
            };
            if neighbour_wire::retention(&message, false).map(|(route, _)| route) != Some(channel) {
                continue;
            }
            bytes = bytes.saturating_add(retained.body.len());
            if bytes > max_bytes {
                break;
            }
            kept.push(retained);
        }
        Ok(kept)
    }

    /// Keep `commit`, a body this host's own device signed, and carry it to
    /// every device on `workspace_id`'s link.
    ///
    /// Answers the host order it was kept at.
    ///
    /// # Errors
    ///
    /// The body does not decode, or the store could not keep it.
    pub fn commit(&self, workspace_id: WorkspaceId, commit: &HostCommit) -> Result<u64, String> {
        self.carry(workspace_id, self.device, commit)
    }

    /// Keep `commit`, `author`'s signed body, and carry it to every device on
    /// `workspace_id`'s link: live to those linked now, and kept for those that
    /// link later.
    ///
    /// # Errors
    ///
    /// As [`Self::commit`].
    pub(crate) fn carry(
        &self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        commit: &HostCommit,
    ) -> Result<u64, String> {
        let message = NeighbourMsg::decode(&commit.body).map_err(|error| error.to_string())?;
        if let Some(link) = self.direct.link(workspace_id) {
            link.carry(author, &message)?;
            return Ok(host_order());
        }
        self.keep(workspace_id, author, &message)?;
        Ok(host_order())
    }

    /// Complete, in the order it was staged, what [`Self::stage_carry`] staged while a
    /// workspace's lock was held: kept at the store with one sync for all of them, then each that
    /// was not held already gone out.
    ///
    /// # Errors
    ///
    /// The store could not keep them; the ones kept before the one that failed are served as the
    /// store serves every frame it keeps.
    pub(crate) fn finish(&self, staged: Vec<Carrying>) -> Result<(), String> {
        for carrying in staged {
            self.carried(carrying)
                .map_err(|error| format!("this host's change was not carried: {error}"))?;
        }
        Ok(())
    }

    /// Keep `message`, `author`'s, in the store of a workspace with no link on this device: live
    /// to those linked later, as the store serves every frame it keeps.
    fn keep(
        &self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        message: &NeighbourMsg,
    ) -> Result<(), String> {
        if let Ok(frame) = tilo_peer_state::store::Frame::of(message) {
            self.store
                .retain(workspace_id, &frame)
                .map_err(|error| error.to_string())?;
        } else if message.governance_workspace().is_some() {
            self.store
                .keep_channel(workspace_id, author, message)
                .map_err(|error| error.to_string())?;
        } else {
            self.store
                .keep_workspace_change(workspace_id, author, message)
                .map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    /// [`Self::carry`] each of `messages`, `author`'s, in order: the frames among them are
    /// kept with one sync between them, so a batch of writes waits for the disk once.
    ///
    /// # Errors
    ///
    /// As [`Self::commit`]; the messages before the one that failed are kept.
    pub(crate) fn carry_all(
        &self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        messages: &[NeighbourMsg],
    ) -> Result<(), String> {
        let staged = self.stage_carry(workspace_id, author, messages)?;
        staged.map_or(Ok(()), |carrying| self.carried(carrying))
    }

    /// The first half of [`Self::carry_all`]: `messages` appended to the store, none synced or
    /// gone out yet, for [`Self::carried`] to finish apart from whatever the caller held while it
    /// staged them, as the store's sync waits for the disk. Messages among which some are kept
    /// apart from the store's frames (a workspace's own changes, without a link) are carried
    /// whole here, and nothing is left.
    ///
    /// # Errors
    ///
    /// As [`Self::commit`].
    pub(crate) fn stage_carry(
        &self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        messages: &[NeighbourMsg],
    ) -> Result<Option<Carrying>, String> {
        if let Some(link) = self.direct.link(workspace_id) {
            let staged = link.stage_carry(author, messages);
            return Ok(Some(Carrying::Link(link, staged)));
        }
        let frames: Vec<tilo_peer_state::store::Frame> = messages
            .iter()
            .map_while(|message| tilo_peer_state::store::Frame::of(message).ok())
            .collect();
        if frames.len() == messages.len() {
            return Ok(Some(Carrying::Store(
                self.store.stage_all(workspace_id, frames),
            )));
        }
        self.carry_apart(workspace_id, author, messages)?;
        Ok(None)
    }

    /// Finish what [`Self::stage_carry`] staged: synced, served, and sent to the devices linked
    /// now.
    ///
    /// # Errors
    ///
    /// The store could not keep them.
    pub(crate) fn carried(&self, carrying: Carrying) -> Result<(), String> {
        match carrying {
            Carrying::Link(link, staged) => link.carried(staged).map(drop),
            Carrying::Store(staged) => self
                .store
                .kept(staged)
                .map(drop)
                .map_err(|error| error.to_string()),
        }
    }

    /// [`Self::carry_all`] of messages some of which are kept apart from the store's frames,
    /// on a workspace no link serves.
    fn carry_apart(
        &self,
        workspace_id: WorkspaceId,
        author: [u8; 32],
        messages: &[NeighbourMsg],
    ) -> Result<(), String> {
        let mut frames = Vec::new();
        for message in messages {
            if let Ok(frame) = tilo_peer_state::store::Frame::of(message) {
                frames.push(frame);
                continue;
            }
            // A message kept elsewhere is kept after the frames before it.
            self.store
                .retain_all(workspace_id, &std::mem::take(&mut frames))
                .map_err(|error| error.to_string())?;
            let body = postcard::to_stdvec(message).map_err(|error| error.to_string())?;
            self.carry(workspace_id, author, &HostCommit { body })?;
        }
        self.store
            .retain_all(workspace_id, &frames)
            .map_err(|error| error.to_string())?;
        Ok(())
    }
}

/// What [`WorkspaceDocuments::stage_carry`] staged: at a link, which sends what it keeps to
/// the devices on it, or at the store alone.
#[cfg(not(target_arch = "wasm32"))]
#[must_use = "staged messages are kept once they are carried"]
pub(crate) enum Carrying {
    Link(
        tilo_peer_state::direct::DirectSync,
        tilo_peer_state::direct::Carrying,
    ),
    Store(tilo_peer_state::store::StagedFrames),
}

#[cfg(not(target_arch = "wasm32"))]
impl std::fmt::Debug for Carrying {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Link(_, staged) => f.debug_tuple("Link").field(staged).finish(),
            Self::Store(staged) => f.debug_tuple("Store").field(staged).finish(),
        }
    }
}

/// The host order of a write kept now: wall-clock nanoseconds, forced strictly
/// past the previous one so a clock step never reorders.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn host_order() -> u64 {
    static LAST: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = tilo_clock::wall()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| {
            u64::try_from(since.as_nanos()).unwrap_or(u64::MAX)
        });
    let previous = LAST
        .fetch_update(
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
            |last| Some(now.max(last.saturating_add(1))),
        )
        .unwrap_or_default();
    now.max(previous.saturating_add(1))
}

/// `message`, `author`'s, as a kept body.
#[cfg(not(target_arch = "wasm32"))]
fn body_of(author: [u8; 32], message: &NeighbourMsg) -> Result<RetainedBody, String> {
    Ok(RetainedBody {
        author,
        body: postcard::to_allocvec(message).map_err(|error| error.to_string())?,
    })
}
