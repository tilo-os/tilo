//! The group a person's own records seal under in a workspace: the group of the reader set
//! that names them alone ([`collab_types::reader_group`]), what a record only its author reads
//! (`readers: author`) seals under.
//!
//! The group follows the person's devices, never the way a copy came here. The device that made
//! the workspace founds it as it comes to hold the workspace, and every other device of the
//! person asks to be let in and waits until it is, whether its copy arrived by join or was handed
//! to it to keep. A device founding a second genesis beside the first would leave each device's
//! private records sealed where the other cannot open them. Only a device the workspace
//! certifies under the person's own root ever asks, and a copy waits until the workspace does: a
//! keeper run by someone else reads none of the group.

use std::sync::Arc;

use super::{HostedWorkspace, Workspaces};

/// How a copy kept here comes to its person's own reader group.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OwnGroup {
    /// This device founds it: it made the workspace.
    Founds,
    /// It asks to be let in and never founds it, waiting on this device of the person's own,
    /// which keeps the group's keys.
    Joins([u8; 32]),
    /// It cannot tell yet: the workspace does not certify this device, or the device it was made
    /// on, so far. Decided again once the workspace's governance moves.
    Waits,
    /// It takes no part: the workspace certifies this device under another root than the
    /// person's, or it was made on a device of another person, which founded no group of this
    /// person's. It keeps what is sealed under the group and opens none of it.
    Outside,
}

/// Whether the workspace `hosted` certifies `device` as one of `person`'s own: `Some(true)` when
/// a certificate of `device` names the person's root, `Some(false)` when it names another root
/// only, `None` when the workspace holds no certificate of `device` yet.
fn persons_device(hosted: &HostedWorkspace, person: [u8; 32], device: [u8; 32]) -> Option<bool> {
    let certificates = hosted.peer().certificates();
    let mut of_device = certificates
        .iter()
        .filter(|cert| cert.device_public_key == device)
        .peekable();
    of_device.peek()?;
    Some(of_device.any(|cert| cert.user_public_key == person))
}

impl Workspaces {
    /// This device's own keys: the one it hosts as and the one it acts as for its person.
    fn own_devices(&self) -> Vec<[u8; 32]> {
        let mut own = vec![self.host_device()];
        own.extend(self.member_device_key());
        own
    }

    /// Whether this device made the workspace `hosted` holds: its governance names this device
    /// as the one it was founded on.
    fn made_here(&self, hosted: &HostedWorkspace) -> bool {
        hosted
            .peer()
            .governance()
            .founder()
            .is_some_and(|founder| self.own_devices().contains(&founder))
    }

    /// How the copy `hosted` comes to `person`'s own reader group ([`OwnGroup`]). Only the
    /// device the workspace was made on founds it, as it comes to keep the workspace. Every other
    /// copy joins it once the workspace certifies both this device and the device the workspace
    /// was made on as the person's, whichever way the copy came here: the group is that device's
    /// genesis, and its other devices let this one in.
    pub(super) fn own_group_of(&self, hosted: &HostedWorkspace, person: [u8; 32]) -> OwnGroup {
        if hosted.member.is_none() && self.made_here(hosted) {
            return OwnGroup::Founds;
        }
        let own = self
            .own_devices()
            .into_iter()
            .map(|device| persons_device(hosted, person, device))
            .max();
        match own.flatten() {
            Some(true) => {}
            Some(false) => return OwnGroup::Outside,
            None => return OwnGroup::Waits,
        }
        // Read on its own: the copy's state is locked while it is read, and naming the founder
        // the person's reads it again.
        let founder = hosted.peer().governance().founder();
        let Some(founder) = founder else {
            return OwnGroup::Waits;
        };
        match persons_device(hosted, person, founder) {
            Some(true) => {}
            Some(false) => return OwnGroup::Outside,
            None => return OwnGroup::Waits,
        }
        // The device serving a copy that arrived by join is waited on when it is the person's: it
        // keeps the group's keys, and hands this copy what it writes.
        let serving = hosted
            .member
            .as_ref()
            .map(super::member::Member::serving)
            .filter(|serving| persons_device(hosted, person, *serving) == Some(true));
        OwnGroup::Joins(serving.unwrap_or(founder))
    }

    /// Found the group of this device's person's own reader set in `workspace`, or take it up
    /// when it was founded already, on a task of its own: a device does so as it comes to hold
    /// the workspace, so the person's first private write looks its keys up and never founds
    /// the group or waits for it. The group is read by the person's devices the workspace
    /// admits, as it is whoever founds it and whenever: founding it early gives no one anything
    /// to read.
    ///
    /// # Errors
    ///
    /// The workspace is not kept here, this device acts for no person or keeps no keys, or the
    /// copy here is one a device keeps of a workspace made elsewhere, or a store of its
    /// ciphertext: such a copy joins the group its person's devices hold, or takes no part, and
    /// never founds a genesis of its own beside theirs.
    pub async fn found_own_group(&self, workspace: &str) -> Result<(), String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let person = self
            .member_identity()?
            .cert
            .user_public_key;
        let keys = self
            .device_keys()
            .ok_or("this device keeps no keys, so it founds no group")?;
        {
            let hosted = state.lock().await;
            if self.holds_as_store(&hosted) {
                return Err(format!(
                    "this device stores workspace {workspace}'s sealed records and reads none of \
                     them, so it founds no group of its readers"
                ));
            }
            if hosted.member.is_some() || !self.made_here(&hosted) {
                return Err(format!(
                    "this device keeps a copy of workspace {workspace}, which was made on another \
                     device: it joins the group its person's own records seal under from that \
                     person's devices and never founds a second one beside theirs"
                ));
            }
        }
        let readers = collab_types::Readers::people([person])
            .map(|set| set.text())
            .ok_or("this device's person names no reader set")?;
        let workspace = workspace.to_owned();
        tokio::spawn(async move {
            if let Some(Err(error)) = keys.group_keys(&workspace, &readers, true).await {
                tracing::debug!(%workspace, %error, "the person's own reader group is not joined yet");
            }
        });
        Ok(())
    }

    /// Decide again how this copy of `workspace` comes to `person`'s own reader group each time
    /// the workspace's governance moves (`moved`), on a task of its own, and join the group once
    /// the workspace certifies this device and the device it was made on as the person's
    /// ([`OwnGroup::Waits`]). Never founds it, and asks nothing until then. Ends once the copy is
    /// kept here no more, or the workspace names this device or its maker under another root.
    pub(super) fn own_group_certified(
        &self,
        keys: &super::DeviceKeys,
        workspace: &str,
        person: [u8; 32],
        mut moved: tokio::sync::broadcast::Receiver<String>,
    ) {
        let keys = Arc::clone(keys);
        let workspace = workspace.to_owned();
        let workspaces = self.downgrade();
        tokio::spawn(async move {
            loop {
                match moved.recv().await {
                    Ok(changed) if changed != workspace => continue,
                    Ok(_) | Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
                }
                let Some(service) = workspaces.upgrade() else {
                    return;
                };
                let Ok(state) = service.workspace(&workspace).await else {
                    return;
                };
                let decided = service.own_group_of(&*state.lock().await, person);
                match decided {
                    OwnGroup::Waits => {}
                    OwnGroup::Joins(keeper) => {
                        service.own_group_joined(&keys, &workspace, person, keeper);
                        return;
                    }
                    OwnGroup::Founds | OwnGroup::Outside => return,
                }
            }
        });
    }

    /// Ask to be let into the group of `person`'s own reader set in `workspace`, never founding
    /// it, on a task of its own: what a copy does whose person's devices hold the workspace
    /// ([`super::GroupKeys::join_group`]). The device that made the workspace founded the group;
    /// its key keepers let this device in once its frames and its own ask meet. Asked again each
    /// time the device's keys of the workspace change while the group cannot be named yet (the
    /// workspace's policy does not name this device so far), never on a timer.
    ///
    /// Until the keys are here this device waits on `keeper`, the person's device that keeps the
    /// group's keys, for them ([`super::still_arriving`]), and what it writes of the person's own
    /// waits with them.
    pub(super) fn own_group_joined(
        &self,
        keys: &super::DeviceKeys,
        workspace: &str,
        person: [u8; 32],
        keeper: [u8; 32],
    ) {
        let Some(readers) = collab_types::Readers::people([person]).map(|set| set.text()) else {
            return;
        };
        let keys = Arc::clone(keys);
        let workspace = workspace.to_owned();
        let workspaces = self.downgrade();
        let keys_wait = super::still_arriving::WaitingFor::Keys;
        self.inner
            .arrivals
            .hold(&workspace, keeper, keys_wait, &readers);
        tokio::spawn(async move {
            let mut seen = 0;
            loop {
                match keys.join_group(&workspace, &readers).await {
                    Some(Ok(_)) => break,
                    Some(Err(error)) => {
                        tracing::debug!(%workspace, %error, "the person's own reader group is not joined");
                        break;
                    }
                    None => {}
                }
                match keys.keys_changed(&workspace, seen).await {
                    Some(next) => seen = next,
                    None => break,
                }
            }
            if let Some(workspaces) = workspaces.upgrade() {
                workspaces
                    .inner
                    .arrivals
                    .arrived(&workspace, keys_wait, &readers);
            }
        });
    }
}
