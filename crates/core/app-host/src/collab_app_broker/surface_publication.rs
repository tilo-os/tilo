//! How a published action surface moves the broker's surfaces generation:
//! only when it changed. Every listing of actions and every open palette
//! reads that generation, so a move with nothing changed is churn, and
//! each move is traced with its cause.

use super::{AppBrokerState, PublishedSurface};
use std::sync::Arc;
use tilo_actions::ActionDescriptor;

impl AppBrokerState {
    /// Record that a published surface changed: the generation moves and
    /// every launch waiting for its app to publish wakes. Each move is
    /// traced with where it came from: every listing and open palette reads
    /// this generation, so a move with nothing changed is churn.
    #[track_caller]
    pub(super) fn surfaces_changed(&self) {
        self.publishers
            .changes
            .send_modify(|generation| *generation = generation.wrapping_add(1));
        tracing::debug!(
            target: "tilo::publications",
            generation = *self.publishers.changes.borrow(),
            cause = %std::panic::Location::caller(),
            "published surfaces changed"
        );
    }

    /// An app published `surface` over `previous`. The surfaces' generation
    /// moves only when it differs: an
    /// app publishing what it already had changes no listing, and moving
    /// the generation for it made every listing and open palette read the
    /// whole surface again, and retired the app directory pages kept for it.
    pub(super) fn surface_republished(
        &self,
        peer: u64,
        surface: &PublishedSurface,
        previous: Option<&PublishedSurface>,
    ) {
        self.register_app_calls(surface);
        if previous == Some(surface) {
            tracing::debug!(
                target: "tilo::publications",
                peer,
                app = %surface.app_id,
                "an unchanged action surface republished; nothing moves"
            );
            return;
        }
        tracing::debug!(
            target: "tilo::publications",
            peer,
            app = %surface.app_id,
            actions = surface.actions.len(),
            changed = ?Self::changed_actions(surface, previous),
            "action surface changed"
        );
        self.surfaces_changed();
    }

    /// The app's calls reach this broker through the device's one registry, under its workspace's
    /// application token: an action of the app's on one of its records, named anywhere, reaches
    /// the process holding that record, and starts one with no window when none does. The
    /// registration belongs to the broker rather than to the connection that published it, so it
    /// outlives every process it starts; a stopped broker answers that it is gone.
    fn register_app_calls(&self, surface: &PublishedSurface) {
        self.answer_app_calls(&surface.route.cluster_id, &surface.app_id);
    }

    /// Answer `app`'s calls in `workspace` here, from this device and every other one of the
    /// workspace ([`Self::register_app_calls`]), unless something answers them already.
    pub(crate) fn answer_app_calls(&self, workspace: &str, app: &str) {
        let Some(providers) = self.services.providers.as_ref() else {
            return;
        };
        providers.keep_invocations(self.itself.clone());
        let provider =
            tilo_workspace_service::workspaces::providers::Providers::app_provider(workspace, app);
        if providers.get(&provider).is_some() {
            return;
        }
        providers.provide_app(
            workspace,
            app,
            tilo_workspace_service::workspaces::providers::Reach::Devices,
            Arc::new(super::action_provider::AppCalls::new(self.itself.clone())),
        );
    }

    /// Describe up to eight changes in publication order. Validated addresses are unique.
    /// Build the index only when the debug event needs it: a removal can otherwise scan the
    /// entire previous surface for every surviving action before the broker answers a read.
    fn changed_actions(
        surface: &PublishedSurface,
        previous: Option<&PublishedSurface>,
    ) -> Vec<String> {
        let before: std::collections::HashMap<_, _> = previous
            .into_iter()
            .flat_map(|old| &old.actions)
            .map(|action| (&action.address, action))
            .collect();
        surface
            .actions
            .iter()
            .filter_map(|action| {
                let old = before.get(&action.address).copied();
                if old == Some(action) {
                    return None;
                }
                let moved =
                    old.map_or_else(|| "new".to_owned(), |held| Self::difference(held, action));
                Some(format!(
                    "{}#{} {moved}",
                    action.address.resource, action.address.action
                ))
            })
            .take(8)
            .collect()
    }

    /// What `now` says differently from `before`, in the few words a reader needs: the labels it
    /// carries, what it shows of the state it acts on, and whether it can run. Clipped at a line's
    /// length: a log line names the field that moved, never a whole contract.
    fn difference(before: &ActionDescriptor, now: &ActionDescriptor) -> String {
        let clipped = |text: String| text.chars().take(120).collect::<String>();
        if before.resource_label != now.resource_label {
            return clipped(format!(
                "label {:?} -> {:?}",
                before.resource_label, now.resource_label
            ));
        }
        if before.action_label != now.action_label {
            return clipped(format!(
                "action {:?} -> {:?}",
                before.action_label, now.action_label
            ));
        }
        if before.state != now.state {
            return clipped(format!("state {:?} -> {:?}", before.state, now.state));
        }
        if before.contract.availability != now.contract.availability {
            return clipped(format!(
                "availability {:?} -> {:?}",
                before.contract.availability, now.contract.availability
            ));
        }
        if before.description != now.description {
            return clipped(format!(
                "description {:?} -> {:?}",
                before.description, now.description
            ));
        }
        if before.contract != now.contract {
            return "contract".to_owned();
        }
        "elsewhere".to_owned()
    }

    /// [`crate::collab_broker::AppActionBroker::publish_surface_for_test`].
    #[cfg(any(test, feature = "test-support"))]
    pub fn publish_surface_for_test(&self, surface: PublishedSurface) {
        let peer = surface.peer_id;
        let Ok(mut published) = self.publishers.surfaces.lock() else {
            return;
        };
        let republished = surface.clone();
        let previous = published.insert(peer, surface);
        drop(published);
        self.surface_republished(peer, &republished, previous.as_ref());
    }
}

#[cfg(test)]
#[test]
fn a_surface_change_describes_only_current_rows_in_the_order_offered() {
    use super::tests::catalogue_surface;

    let mut old = catalogue_surface(9, "workspace", "gone");
    old.actions
        .extend(catalogue_surface(9, "workspace", "kept").actions);
    old.actions
        .extend(catalogue_surface(9, "workspace", "renamed").actions);
    let mut now = catalogue_surface(9, "workspace", "new");
    now.actions
        .extend(old.actions.iter().skip(1).rev().cloned());
    now.actions.get_mut(1).expect("renamed row").action_label = "Open here".into();
    assert_eq!(
        AppBrokerState::changed_actions(&now, Some(&old)),
        [
            "new#open new",
            r#"renamed#open action "Open" -> "Open here""#
        ],
    );
    assert!(AppBrokerState::changed_actions(&now, Some(&now)).is_empty());
    for n in 0..10 {
        now.actions
            .extend(catalogue_surface(9, "workspace", &format!("added-{n}")).actions);
    }
    let changes = AppBrokerState::changed_actions(&now, Some(&old));
    assert_eq!(changes.len(), 8);
    assert_eq!(changes.last().map(String::as_str), Some("added-5#open new"));
}
