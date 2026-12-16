//! The workspace changes a member's device makes itself: their heads, what it
//! publishes past them, and whether a change has come back committed.

use super::StatePeer;
use automerge::ReadDoc;

/// What a device's change is in a copy's base generation: held as the base's state, not covered by
/// this base, or named by the base's coverage but not held safely enough to drop.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BaseCoverage {
    /// No base covers the change: it is the copy's to build on as it stands.
    NotCovered,
    /// The base holds the change's effect, and the copy verified the base and its member list
    /// lists the device: nothing is left to build on.
    Held,
    /// The base holds the device's row marked removed: the base holds what the change wrote,
    /// and the device is not one of its workspace's, so the copy's governance decides what the
    /// device signs next.
    Removed,
    /// The base names the change's number but is not one the copy verified.
    Unproven(String),
    /// The base names the change's number but its member list does not list the device.
    Unlisted,
}

impl StatePeer {
    /// The heads of the committed workspace document, `None` without one. Equal
    /// heads at two moments mean nothing was committed to the workspace between
    /// them.
    pub fn workspace_heads(&self) -> Option<Vec<automerge::ChangeHash>> {
        Some(self.core.workspace_doc.as_deref()?.committed_heads())
    }

    /// The workspace document's changes past `heads`, encoded, in causal order:
    /// what a member's device publishes of a change it made itself.
    #[must_use]
    pub fn workspace_changes_since(&self, heads: &[automerge::ChangeHash]) -> Vec<Vec<u8>> {
        let Some(workspace) = self.core.workspace_doc.as_deref() else {
            return Vec::new();
        };
        workspace
            .clone()
            .get_changes(heads)
            .into_iter()
            .map(|change| change.raw_bytes().to_vec())
            .collect()
    }

    /// The generation of the workspace's history this copy holds: zero for one never founded
    /// again.
    #[must_use]
    pub fn workspace_generation(&self) -> u64 {
        self.core
            .workspace_doc
            .as_deref()
            .map_or(0, crate::workspace::base::generation)
    }

    /// The changes `device` signed into this copy of the workspace as its own admission, in
    /// every generation of its history, with what they build on, encoded in causal order: what
    /// a later admission of the device builds on, so it never signs a second change under a
    /// number it signed one under ([`crate::own_admission`]). Empty where it signed none here.
    #[must_use]
    pub fn own_admissions(&self, device: &[u8; 32]) -> Vec<Vec<u8>> {
        let Some(workspace) = self.core.workspace_doc.as_deref() else {
            return Vec::new();
        };
        let generation = crate::workspace::base::generation(workspace);
        let actors: Vec<_> = (0..=generation)
            .map(|generation| crate::workspace_device_actor_at(device, generation))
            .collect();
        let mut document = workspace.clone();
        let changes = document.get_changes(&[]);
        let mut wanted: std::collections::HashSet<automerge::ChangeHash> = changes
            .iter()
            .filter(|change| actors.contains(change.actor_id()))
            .map(automerge::Change::hash)
            .collect();
        if wanted.is_empty() {
            return Vec::new();
        }
        // Causal order puts every change after what it builds on: walking it backwards takes
        // in each change's dependencies before they are passed.
        for change in changes.iter().rev() {
            if wanted.contains(&change.hash()) {
                wanted.extend(change.deps().iter().copied());
            }
        }
        changes
            .iter()
            .filter(|change| wanted.contains(&change.hash()))
            .map(|change| change.raw_bytes().to_vec())
            .collect()
    }

    /// Whether the workspace document holds the change `hash`.
    #[must_use]
    pub fn workspace_holds_change(&self, hash: &automerge::ChangeHash) -> bool {
        self.core
            .workspace_doc
            .as_deref()
            .is_some_and(|workspace| workspace.has_change(hash))
    }

    /// What `device`'s change `change` is in this copy's base: the base started the history over
    /// from its state, so a change written against the history it replaced is held as its effect
    /// once the base holds that change, though the change itself is gone. A base that named the
    /// number with a change another device made does not hold it. That holds only where the base is
    /// one this copy verified (a signed compaction by a device of the workspace's owner or an
    /// administrator, as its own member list names them) and the base's member list lists `device`
    /// at the role it was admitted with ([`BaseCoverage::Held`]). A base that names the number but
    /// is unproven, does not name the change, or does not list the device holds nothing here
    /// ([`BaseCoverage::Unproven`], [`BaseCoverage::NotCovered`], [`BaseCoverage::Unlisted`]); one
    /// whose row for the device is kept marked removed holds what the change wrote and the device
    /// is no member ([`BaseCoverage::Removed`]).
    #[must_use]
    pub fn base_coverage(&self, device: &[u8; 32], change: &automerge::Change) -> BaseCoverage {
        let Some(doc) = self.core.workspace_doc.as_deref() else {
            return BaseCoverage::NotCovered;
        };
        if crate::workspace::base::generation(doc) == 0 {
            return BaseCoverage::NotCovered;
        }
        let Ok(base) = Self::base_document(doc) else {
            return BaseCoverage::Unproven("the base could not be read".to_owned());
        };
        // The base must hold this change, not merely the number it took, as the base change itself
        // wrote it: a later write of those keys is any writer's, and a change another device put
        // under this actor's number leaves the device's own to build on and to offer again.
        let replaced = crate::workspace::base::replaced(&base);
        if !crate::workspace::base::holds(&base, change.actor_id(), change.seq(), &change.hash())
            || !(replaced.is_empty() || replaced.contains(&change.hash().0))
        {
            return BaseCoverage::NotCovered;
        }
        let workspace = &self.core.workspace;
        // A base this copy took in passed its verification then; a base merely offered does not
        // count, so it is checked again here.
        if let Err(refusal) = crate::workspace::compaction::verified_start(doc, workspace) {
            return BaseCoverage::Unproven(refusal.to_string());
        }
        // The base's member list must list the device itself: its row there, and its person a
        // member whose role the admission gave.
        let governance = crate::workspace::governance_of(Some(&base));
        let Some(row) = governance.identities.get(&hex::encode(device)) else {
            return BaseCoverage::Unlisted;
        };
        let Ok(row) = crate::workspace::identity_row(row) else {
            return BaseCoverage::Unlisted;
        };
        // A row kept after the device was taken off the member list is not a listing: the base
        // holds it for the history that names it, and its device is no member's device.
        if row.removed {
            return BaseCoverage::Removed;
        }
        let policy = crate::members::replay(&base, workspace);
        if policy
            .role_of(&hex::encode(row.device_cert.user_public_key))
            .is_none()
        {
            return BaseCoverage::Unlisted;
        }
        BaseCoverage::Held
    }

    /// What `device`'s own change `change` is in this copy: [`BaseCoverage::Held`] when the copy
    /// holds it, else what its base holds of it ([`Self::base_coverage`]).
    #[must_use]
    pub fn own_change(&self, device: &[u8; 32], change: &automerge::Change) -> BaseCoverage {
        if self.workspace_holds_change(&change.hash()) {
            return BaseCoverage::Held;
        }
        self.base_coverage(device, change)
    }

    /// `doc`'s history forked at its base change: the workspace as the base holds it.
    fn base_document(doc: &automerge::AutoCommit) -> Result<automerge::AutoCommit, String> {
        let mut whole = doc.clone();
        let base = crate::workspace::base::root(&mut whole).ok_or("no base")?;
        whole.fork_at(&[base]).map_err(|error| error.to_string())
    }

    /// Whether `candidate`, the workspace document an input made, holds a
    /// change waiting for parents no change held before waited for: it came
    /// ahead of what it builds on, or what it builds on never came. Nothing
    /// here can apply it, so its sender is asked for the state it holds.
    pub(super) fn newly_waiting(&self, candidate: &automerge::AutoCommit) -> bool {
        let waited: std::collections::BTreeSet<automerge::ChangeHash> = self
            .core
            .workspace_doc
            .as_deref()
            .map(|doc| doc.get_missing_deps(&[]).into_iter().collect())
            .unwrap_or_default();
        candidate
            .get_missing_deps(&[])
            .iter()
            .any(|missing| !waited.contains(missing))
    }
}
