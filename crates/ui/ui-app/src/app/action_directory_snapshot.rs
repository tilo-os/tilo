//! The app's hold on its directory snapshot
//! ([`collaboration::action_directory`]): the observation a revision is reused
//! under, and the snapshots pinned for local input.
use super::{App, ResourceCacheKey};
pub(super) use ::collaboration::action_directory::ActionDirectorySnapshot;
use runtime_collab::ActionDirectoryRow;
use std::collections::HashMap;
use tilo_actions::{ActionAddress, ActionDescriptor, ResourceSpec};
#[cfg(test)]
#[path = "directory_effective_observation.rs"]
mod effective;

#[derive(Clone, PartialEq, Eq)]
pub(super) struct DirectoryObservation {
    pub key: ResourceCacheKey,
    pub registry_generation: u64,
    pub root_domain: tilo_ui_base::widget::ActionDirectoryInvocationDomain,
    pub provider_domains: Vec<tilo_ui_base::widget::ActionDirectoryInvocationDomain>,
    pub permission_generation: u64,
    pub route: Option<::collaboration::AcceptedRoute>,
    pub root_revision: Option<String>,
    pub providers: Vec<String>,
}

impl DirectoryObservation {
    fn reusable_model_projection(&self) -> bool {
        self.key.mutation_generation != u64::MAX
            && self.registry_generation != u64::MAX
            && self.root_domain.is_supported()
            && self
                .provider_domains
                .iter()
                .all(|domain| domain.is_supported())
    }

    fn same_non_scheduling_fields(&self, other: &Self) -> bool {
        self.permission_generation == other.permission_generation
            && self.route == other.route
            && self.root_revision == other.root_revision
            && self.providers == other.providers
            && self.registry_generation == other.registry_generation
            && self.root_domain == other.root_domain
            && self.provider_domains == other.provider_domains
    }
}

/// What the app published before a snapshot it holds was borrowed to answer a
/// page at an older revision: what is put back after.
pub(super) struct BorrowedDirectory {
    stamp: Option<(std::rc::Rc<DirectoryObservation>, String)>,
    snapshot: Option<std::rc::Rc<ActionDirectorySnapshot>>,
    cursors: HashMap<String, super::ActionDirectoryCursor>,
    borrowed: ModelDirectoryCandidate,
}

/// An inert, one-pass candidate. Real model sync and fresh publication still
/// run. No executable declaration or permission decision is retained here.
pub(super) struct ModelDirectoryCandidate {
    observation: std::rc::Rc<DirectoryObservation>,
    revision: String,
    snapshot: std::rc::Rc<ActionDirectorySnapshot>,
    cursors: HashMap<String, super::ActionDirectoryCursor>,
}

/// A pre-event inert directory retained only for local mutation admission.
/// Dropping the last owner makes the revision unavailable to the local RPC.
#[derive(Clone)]
pub(super) struct LocalDocumentDirectoryPin {
    revision: String,
    snapshot: std::rc::Rc<ActionDirectorySnapshot>,
}

impl App {
    pub(super) fn resolve_local_document_action_directory(
        &self,
        revision: &str,
        resource: &str,
        action: &str,
    ) -> runtime_collab::ActionDirectoryResolution {
        let mut revision_found = false;
        let Some(pin) = self
            .actions
            .local_document_directory_pins
            .iter()
            .filter_map(std::rc::Weak::upgrade)
            .find(|pin| {
                if pin.revision != revision {
                    return false;
                }
                revision_found = true;
                pin.snapshot
                    .actions
                    .contains_key(&ActionAddress::new(resource, action))
            })
        else {
            return if revision_found {
                runtime_collab::ActionDirectoryResolution::NotFound
            } else {
                runtime_collab::ActionDirectoryResolution::StaleRevision
            };
        };
        // No live provider fallback: only rows actually frozen before input
        // may explain an already-applied mutation.
        pin.snapshot
            .actions
            .get(&ActionAddress::new(resource, action))
            .map_or(runtime_collab::ActionDirectoryResolution::NotFound, |row| {
                runtime_collab::ActionDirectoryResolution::Found {
                    row: Box::new(ActionDirectoryRow::clone(row)),
                    revision: Some(pin.revision.clone()),
                }
            })
    }
}

impl App {
    pub(super) fn begin_model_directory_refresh(&mut self) -> Option<ModelDirectoryCandidate> {
        if self.action_publication_failure.is_some() || !self.collaboration.manager.is_connected() {
            return None;
        }
        self.try_action_directory_revision().ok()?;
        if !self
            .actions
            .action_directory_stamp
            .as_ref()?
            .0
            .reusable_model_projection()
        {
            return None;
        }
        self.actions
            .action_directory_snapshot
            .as_ref()?
            .effective_invocations?;
        let snapshot = self.actions.action_directory_snapshot.as_ref()?.clone();
        let (observation, revision) = self.actions.action_directory_stamp.as_ref()?.clone();
        Some(ModelDirectoryCandidate {
            observation,
            revision,
            snapshot,
            cursors: std::mem::take(&mut self.actions.action_directory_cursors),
        })
    }

    pub(super) fn finish_model_directory_refresh(
        &mut self,
        candidate: Option<ModelDirectoryCandidate>,
    ) {
        let Some(candidate) = candidate else { return };
        if self.action_publication_failure.is_some()
            || !self.collaboration.manager.is_connected()
            || self.try_action_directory_revision().is_err()
        {
            return;
        }
        let Some(snapshot) = &self.actions.action_directory_snapshot else {
            return;
        };
        let Some((observation, revision)) = &mut self.actions.action_directory_stamp else {
            return;
        };
        if *revision == candidate.revision {
            // Nothing re-derived the directory during this pass (an idle
            // hosted pump): the same revision still names the same snapshot,
            // so the cursors issued for it remain valid.
            for (key, cursor) in candidate.cursors {
                self.actions
                    .action_directory_cursors
                    .entry(key)
                    .or_insert(cursor);
            }
            return;
        }
        if observation.reusable_model_projection()
            && observation.same_non_scheduling_fields(&candidate.observation)
            && snapshot == &candidate.snapshot
        {
            // Retain the NEW observation and freshly materialized snapshot. Only
            // their externally visible revision/cursors can remain continuous.
            *revision = candidate.revision;
            self.actions.action_directory_cursors = candidate.cursors;
        }
    }

    pub(super) fn capture_action_directory_snapshot(
        &mut self,
        resources: &[ResourceSpec],
        descriptors: &[ActionDescriptor],
    ) {
        // A publication learnt which ids more than one component publishes: a read after the
        // directory moved on does not build the surface again to learn them.
        self.actions.action_directory_learnt = true;
        // Establish current ownership/generation observations before comparing data.
        if self.try_action_directory_revision().is_err() {
            return;
        }
        let visible = self.directory_explicit_visibilities(resources);
        let snapshot = ActionDirectorySnapshot::build(resources, descriptors, |resource| {
            visible.get(resource.id.as_str()).cloned()
        });
        if self.actions.action_directory_snapshot.as_deref() != Some(&snapshot) {
            // A pass that re-derived the directory without changing what it
            // lists (a sync, a wake) continues the revision readers hold, so
            // a paged read of a busy app still reads one snapshot.
            let retired = self.actions.action_directory_retired.take();
            let reusable = retired.as_ref().is_some_and(|retired| {
                self.actions
                    .action_directory_stamp
                    .as_ref()
                    .is_some_and(|(observation, _)| {
                        observation.reusable_model_projection()
                            && observation.same_non_scheduling_fields(&retired.observation)
                    })
                    && *retired.snapshot == snapshot
            });
            self.actions.action_directory_cursors.clear();
            if let Some((_, revision)) = &mut self.actions.action_directory_stamp {
                match retired {
                    Some(retired) if reusable => {
                        *revision = retired.revision;
                        self.actions.action_directory_cursors = retired.cursors;
                    }
                    other => {
                        // The directory moved on: what the last revision named
                        // is kept for a reader still paging it, unless one is
                        // already kept and has not finished. Its own snapshot
                        // is what that reader reads on in.
                        if let Some(retired) = other
                            && self.actions.action_directory_borrowed.is_none()
                        {
                            self.actions.action_directory_borrowed = Some(retired);
                        }
                        *revision = format!("v5:{}", uuid::Uuid::new_v4());
                    }
                }
            }
            self.actions.action_directory_snapshot = Some(std::rc::Rc::new(snapshot));
        }
    }

    /// Set the directory `revision` named as the one this app answers from,
    /// for one page: a reader paging that revision reads on in the snapshot it
    /// started on, whatever changed meanwhile. What was published before it is
    /// handed back for [`Self::return_borrowed_directory`]; `None` when the
    /// revision names nothing this app still holds.
    pub(super) fn borrow_retired_directory(&mut self, revision: &str) -> Option<BorrowedDirectory> {
        let held = |candidate: &Option<ModelDirectoryCandidate>| {
            candidate
                .as_ref()
                .is_some_and(|held| held.revision == revision)
        };
        let borrowed = if held(&self.actions.action_directory_retired) {
            self.actions.action_directory_retired.take()?
        } else if held(&self.actions.action_directory_borrowed) {
            self.actions.action_directory_borrowed.take()?
        } else {
            return None;
        };
        let saved = BorrowedDirectory {
            stamp: self.actions.action_directory_stamp.take(),
            snapshot: self.actions.action_directory_snapshot.take(),
            cursors: std::mem::take(&mut self.actions.action_directory_cursors),
            borrowed,
        };
        self.actions.action_directory_stamp = Some((
            std::rc::Rc::clone(&saved.borrowed.observation),
            saved.borrowed.revision.clone(),
        ));
        self.actions.action_directory_snapshot = Some(std::rc::Rc::clone(&saved.borrowed.snapshot));
        self.actions
            .action_directory_cursors
            .clone_from(&saved.borrowed.cursors);
        Some(saved)
    }

    /// Put back what was published before [`Self::borrow_retired_directory`].
    /// A read that goes on keeps the borrowed snapshot and the cursors its
    /// page handed out, so its next page finds them; one that ended leaves
    /// the place free for the next reader.
    pub(super) fn return_borrowed_directory(&mut self, mut saved: BorrowedDirectory, ended: bool) {
        saved.borrowed.cursors = std::mem::take(&mut self.actions.action_directory_cursors);
        self.actions.action_directory_stamp = saved.stamp.take();
        self.actions.action_directory_snapshot = saved.snapshot.take();
        self.actions.action_directory_cursors = std::mem::take(&mut saved.cursors);
        self.actions.action_directory_borrowed = (!ended).then_some(saved.borrowed);
    }

    /// The directory went stale: what its revision named is set aside for
    /// [`Self::capture_action_directory_snapshot`] to compare against. A
    /// revision handed out before its snapshot was captured named nothing
    /// new, so the directory set aside before it stays.
    pub(super) fn retire_action_directory(&mut self) {
        let cursors = std::mem::take(&mut self.actions.action_directory_cursors);
        let snapshot = self.actions.action_directory_snapshot.take();
        let stamp = self.actions.action_directory_stamp.take();
        if let (Some(snapshot), Some((observation, revision))) = (snapshot, stamp) {
            self.actions.action_directory_retired = Some(ModelDirectoryCandidate {
                observation,
                revision,
                snapshot,
                cursors,
            });
        }
    }
}
