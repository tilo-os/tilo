//! A workspace's document starting over from a base ([`workspace::base`]).
use super::{StatePeer, err, workspace};
use automerge::ReadDoc as _;
use tilo_lock::MutexRecover as _;

impl StatePeer {
    /// Start the workspace's document over from a base holding its state as
    /// it stands, signed by `device` with `key` at `now` as the workspace's
    /// compaction ([`workspace::compaction`]): a member admitted from then on
    /// is given the workspace as it stands, not what was withdrawn before.
    /// Every receiver takes it only from a device of the workspace's owner or
    /// of an administrator, so only theirs make one that reaches anyone.
    /// Returns whether it did: a document holding nothing past a base its
    /// maker signed stays as it is.
    ///
    /// # Errors
    /// `device` is not of the workspace's owner or an administrator, or the
    /// base could not be built or signed.
    pub fn compact_workspace(
        &mut self,
        device: &tilo_user_identity::DeviceCert,
        key: &dyn collab_types::signer::DeviceSigner,
        now: web_time::SystemTime,
    ) -> Result<bool, String> {
        let Some(held) = self.core.workspace_doc.clone() else {
            return Ok(false);
        };
        if !self.administers_history(&device.user_public_key) {
            return Err(
                "only a device of the workspace's owner or of an administrator compacts it".into(),
            );
        }
        let mut doc = (*held).clone();
        if doc.get_heads().is_empty()
            || (!workspace::compaction::names_no_maker(&doc)
                && workspace::compaction::nothing_past_base(&mut doc))
        {
            return Ok(false);
        }
        // The base starts the workspace's history again as its next generation, so it is signed
        // under this device's actor of that generation: the history it replaces keeps what it
        // gave this device's numbers, and no copy that still holds it can take the base's
        // writer's changes for the ones of the same numbers it holds.
        let actor = self.workspace_actor_in(
            &device.device_public_key,
            crate::workspace::base::generation(&held).saturating_add(1),
        );
        let at_ns = u64::try_from(
            now.duration_since(web_time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
        )
        .unwrap_or(u64::MAX);
        let base = workspace::compaction::compact(
            &doc,
            actor,
            (device, key),
            &self.core.workspace,
            at_ns,
        )?;
        // The base holds the state as it stood, so every receipt the held state checked is
        // still checked: starting over must not make the next admission read them all.
        self.core.workspace_doc = Some(held.rebased_into(base));
        Ok(true)
    }

    /// Write again onto the newer base this copy adopted from `before` the
    /// changes `device` made there that the base does not hold
    /// ([`workspace::base::carried`]): a holder that wrote against the
    /// history its base maker replaced keeps what it wrote. Returns whether
    /// anything was carried; a copy that adopted no newer base carries nothing.
    ///
    /// # Errors
    /// The documents could not be read or written.
    pub fn carry_onto_base(&mut self, before: &Self, device: &[u8; 32]) -> Result<bool, String> {
        let (Some(was), Some(is)) = (
            before.core.workspace_doc.as_deref(),
            self.core.workspace_doc.as_deref(),
        ) else {
            return Ok(false);
        };
        if workspace::base::generation(is) <= workspace::base::generation(was) {
            return Ok(false);
        }
        let mut doc = is.clone();
        // The change is written on the base this copy adopted, as that generation numbers it;
        // the base names what it holds of the numbers the replaced history gave this device.
        let held_as = self.workspace_actor_in(device, workspace::base::generation(was));
        let actor = self.workspace_actor_in(device, workspace::base::generation(&doc));
        // The changes carried are this device's own, written again: this copy signs them.
        let key = self
            .device_signer()
            .filter(|key| key.device_public_key() == *device)
            .ok_or("this copy holds no key to carry its own changes onto a base")?;
        if !workspace::base::carried(was, &mut doc, (&held_as, &actor), key.as_ref())
            .map_err(err)?
        {
            return Ok(false);
        }
        let apps = self
            .core
            .workspace_doc
            .as_ref()
            .and_then(|held| held.apps_read().cloned());
        let mut carried: crate::cached_document::CachedDocument = doc.into();
        carried.with_apps(apps.as_ref());
        self.core.workspace_doc = Some(carried);
        Ok(true)
    }
}

impl StatePeer {
    /// Whether the workspace's history starts from a base that names no
    /// device that made it ([`workspace::compaction::names_no_maker`]): no
    /// server or device that holds nothing of it yet takes it in until a device
    /// of its owner or of an administrator starts it over
    /// ([`Self::compact_workspace`]).
    #[must_use]
    pub fn base_names_no_maker(&self) -> bool {
        self.core
            .workspace_doc
            .as_deref()
            .is_some_and(workspace::compaction::names_no_maker)
    }
}

impl StatePeer {
    /// Why every device refuses a whole copy of the workspace, when the history past its base
    /// holds a member write no operation of its writer's signed, or one this build cannot read.
    /// A base its owner's or an administrator's device signs ([`Self::compact_workspace`]) holds
    /// the workspace as it stands, and is taken in.
    #[must_use]
    pub fn holds_unsigned_member_writes(&self) -> Option<String> {
        let doc = self.core.workspace_doc.as_deref()?;
        workspace::membership::holds_unsigned(
            &mut automerge::AutoCommit::clone(doc),
            &self.core.workspace,
        )
        .map(|refusal| refusal.to_string())
    }

    /// Keep `doc` as the workspace, unjudged, as an older build took a history in
    /// ([`crate::fixture::written_apart`]).
    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn keep_unjudged(&mut self, doc: automerge::AutoCommit) {
        self.core.workspace_doc = Some(doc.into());
    }
}

/// Changes past a base after which the workspace's history starts over from a new one, however
/// light they are ([`StatePeer::compaction_due`]).
const MAX_CHANGES_PAST_BASE: usize = 256;
/// The changes' weight past which even a small workspace's history starts over
/// ([`StatePeer::compaction_due`]).
const MIN_WEIGHT_PAST_BASE: usize = 64 * 1024;

impl StatePeer {
    /// Whether the workspace's history is due to start over from a new base
    /// ([`Self::compact_workspace`]), with someone `arriving` or not.
    ///
    /// A newcomer is sent the base and every change after it, and a member
    /// already in only the changes: so the history starts over once the
    /// changes past its base weigh half as much as the base itself (or there
    /// are [`MAX_CHANGES_PAST_BASE`] of them). A newcomer then fetches at
    /// most about one and a half times the workspace as it stands, however
    /// long it has run, and each change's share of the bases written is no
    /// more than twice its own size. A small workspace's base is cheap, so it
    /// starts over no more often than every [`MIN_WEIGHT_PAST_BASE`]. An
    /// arrival after something past the base was taken back (a value
    /// overwritten or deleted: a shared window closed, a member removed, a
    /// name changed) starts it over whatever its weight: replayed that
    /// history, a newcomer would read what was taken back before they came.
    #[must_use]
    pub fn compaction_due(&self, arriving: bool) -> bool {
        let Some(held) = self.core.workspace_doc.as_deref() else {
            return false;
        };
        let mut doc = automerge::AutoCommit::clone(held);
        let base = workspace::base::root(&mut doc);
        let base_weight = base.map_or(0, |base| {
            let weighed = *self.core.base_weight.lock_recover();
            if let Some((weighed_base, weight)) = weighed
                && weighed_base == base
            {
                return weight;
            }
            let weight = doc
                .get_change_by_hash(&base)
                .map_or(0, |change| change.raw_bytes().len());
            *self.core.base_weight.lock_recover() = Some((base, weight));
            weight
        });
        let past = doc.get_changes(base.as_slice());
        let weight: usize = past.iter().map(|change| change.raw_bytes().len()).sum();
        if past.len() >= MAX_CHANGES_PAST_BASE
            || weight >= (base_weight / 2).max(MIN_WEIGHT_PAST_BASE)
        {
            return true;
        }
        arriving
            && past.iter().any(|change| {
                change
                    .decode()
                    .operations
                    .iter()
                    .any(|op| !op.pred.is_empty())
            })
    }
}

#[cfg(test)]
mod tests {
    use crate::fixture::{Founding, WORKSPACE, at, device};
    use crate::workspace::compaction;

    /// A history starting from a base that names no maker is one no newcomer
    /// takes in: the owner's device starts it over from a base it signs, even
    /// with nothing written past the unsigned one.
    #[test]
    fn an_owners_device_signs_a_base_that_names_no_maker_again() {
        let (key, owner) = device(1, 2);
        let mut peer = Founding::by(&(key.clone(), owner.clone())).peer();
        let held = peer.core.workspace_doc.clone().unwrap();
        let unsigned = crate::workspace::base::rebase(
            &held,
            peer.workspace_actor_in(&owner.device_public_key, 1),
            &key,
        )
        .unwrap();
        peer.core.workspace_doc = Some(held.rebased_into(unsigned));
        assert!(peer.base_names_no_maker());
        assert_eq!(
            compaction::verified_start(peer.core.workspace_doc.as_deref().unwrap(), WORKSPACE),
            Err(compaction::CompactionRefusal::Unsigned)
        );

        assert!(peer.compact_workspace(&owner, &key, at()).unwrap());
        assert!(!peer.base_names_no_maker());
        assert_eq!(
            compaction::verified_start(peer.core.workspace_doc.as_deref().unwrap(), WORKSPACE),
            Ok(())
        );
    }
}
