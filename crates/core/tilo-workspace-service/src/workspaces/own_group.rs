//! The group a person's own records seal under in a workspace: the group of the reader set
//! that names them alone ([`collab_types::reader_group`]), what a record only its author reads
//! (`readers: author`) seals under.
//!
//! The group follows the person's devices, never the way a copy came here. Who may found it is
//! one rule ([`tilo_peer_state::StatePeer::founds_own_group`]), which the device's key service
//! asks too before any write founds it. The device that made the workspace founds it as it comes
//! to keep the workspace, and every other device of the person asks to be let in and waits until
//! it is, whether its copy arrived by join or was handed to it to keep. Where no device of the
//! person made the workspace, the first of theirs to write privately founds it. Only a device the
//! workspace certifies under the person's own root ever asks, and a copy waits until the
//! workspace does: a keeper run by someone else reads none of the group.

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
    /// It asks nothing as it comes to keep the workspace: the workspace certifies this device
    /// under another root than the person's, and it reads none of the group; or the workspace
    /// was made on another person's device, and the first private write of the person's founds
    /// the group where the rule lets it.
    Outside,
}

impl Workspaces {
    /// This device's own keys: the one it hosts as and the one it acts as for its person.
    fn own_devices(&self) -> Vec<[u8; 32]> {
        let mut own = vec![self.host_device()];
        own.extend(self.member_device_key());
        own
    }

    /// How the copy `hosted` comes to `person`'s own reader group ([`OwnGroup`]). Only the
    /// device the workspace was made on founds it, as it comes to keep the workspace. Every other
    /// copy joins it once the workspace certifies both this device and the device the workspace
    /// was made on as the person's, whichever way the copy came here: the group is that device's
    /// genesis, and its other devices let this one in.
    pub(super) fn own_group_of(&self, hosted: &HostedWorkspace, person: [u8; 32]) -> OwnGroup {
        let own = self.own_devices();
        let keeps = hosted.member.is_none();
        let serving = hosted.member.as_ref().map(super::member::Member::serving);
        let peer = hosted.peer();
        let founder = peer.governance().founder();
        if peer.founds_own_group(&own, keeps, person).is_ok() {
            let made_here = keeps && founder.is_some_and(|founder| own.contains(&founder));
            return if made_here {
                OwnGroup::Founds
            } else {
                OwnGroup::Outside
            };
        }
        match own
            .iter()
            .map(|device| peer.certifies_as(*device, person))
            .max()
            .flatten()
        {
            Some(true) => {}
            Some(false) => return OwnGroup::Outside,
            None => return OwnGroup::Waits,
        }
        let Some(founder) = founder else {
            return OwnGroup::Waits;
        };
        if peer.certifies_as(founder, person) != Some(true) {
            return OwnGroup::Waits;
        }
        // The device serving a copy that arrived by join is waited on when it is the person's: it
        // keeps the group's keys, and hands this copy what it writes.
        let serving = serving.filter(|serving| peer.certifies_as(*serving, person) == Some(true));
        drop(peer);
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
    /// The workspace is not kept here, this device acts for no person or keeps no keys, the
    /// copy here is a store of its ciphertext, or the rule lets this device found no group of
    /// its person's own here ([`tilo_peer_state::StatePeer::founds_own_group`]): it joins the
    /// group its person's devices hold, waits for the workspace to certify it, or takes no part.
    pub async fn found_own_group(&self, workspace: &str) -> Result<(), String> {
        let state = self
            .workspace(workspace)
            .await
            .map_err(|error| error.to_string())?;
        let keys = self
            .device_keys()
            .ok_or("this device keeps no keys, so it founds no group")?;
        // The group belongs to the person whose workspace it is: a site keeping another
        // person's workspace founds none of that person's own reader group.
        let person = {
            let hosted = state.lock().await;
            if self.holds_as_store(&hosted) {
                return Err(format!(
                    "this device stores workspace {workspace}'s sealed records and reads none of \
                     them, so it founds no group of its readers"
                ));
            }
            let person = hosted.peer().owner();
            let own = self.own_devices();
            hosted
                .peer()
                .founds_own_group(&own, hosted.member.is_none(), person)
                .map_err(|why| {
                    format!(
                        "this device never founds the group the person's own records seal under \
                         in {workspace}: {why}"
                    )
                })?;
            person
        };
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::workspaces::fixtures::{device_cert, test_host};
    use ed25519_dalek::SigningKey;
    use tilo_user_identity::DeviceCapabilities;

    /// A site keeps another person's workspace on their root's word: the group it belongs to is
    /// that person's own, and the site operator's device neither founds nor joins it.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_site_run_by_another_person_founds_or_joins_no_group_of_the_workspace_person() {
        let state = tempfile::tempdir().unwrap();
        let alice = SigningKey::from_bytes(&[1; 32]);
        let (site_key, site_cert) = device_cert(&alice, "site", DeviceCapabilities::primary());
        let site = test_host(state.path(), &site_key, &site_cert).await;
        let bob = SigningKey::from_bytes(&[2; 32]);
        let bob_person = bob.verifying_key().to_bytes();
        let workspace = tilo_action_policy::roles::person_workspace_id(&bob_person);
        let said = tilo_action_policy::kept_for_statement(
            &hex::encode(bob_person),
            &hex::encode(site_cert.device_public_key),
            &workspace,
            1,
        );
        let word = hex::encode(ed25519_dalek::Signer::sign(&bob, &said).to_bytes());
        let words = site
            .workspaces()
            .kept::<crate::workspaces::ownership::RootWords>();
        tilo_lock::MutexRecover::lock_recover(&words.0).insert(workspace.clone(), (1, word));
        site.workspaces()
            .create_for("Bob's", Some(&workspace), bob_person)
            .await
            .expect("the site makes Bob's workspace");
        let hosted = site.workspaces().workspace(&workspace).await.unwrap();
        let decided = site
            .workspaces()
            .own_group_of(&*hosted.lock().await, bob_person);
        assert!(
            matches!(decided, OwnGroup::Outside),
            "the site founds or joins no group of Bob's: {decided:?}"
        );
        assert!(
            site.workspaces().found_own_group(&workspace).await.is_err(),
            "the site never founds the group Bob's own records seal under"
        );
    }
}
