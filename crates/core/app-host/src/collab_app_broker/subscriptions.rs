//! What a local subscriber of a channel is sent besides live traffic.
use super::{ChannelSubscribers, ContextUpdate, CrdtRoute};
use tokio::sync::mpsc;

impl super::AppBrokerState {
    /// Tell a new context subscriber of `channel_id` the records of its app's trees
    /// ([`collab_types::document::DocumentId::tree`]: a chain's parts, a container's children)
    /// the workspace holds here ([`crate::services::WorkspaceAuthority::app_records`]). The
    /// workspace replays its records to a device once, when it joins, before any window of an app
    /// may run; a window opened later, or after a restart, would otherwise never hold them (a
    /// chat's messages from before this device joined). Opening a record still asks its
    /// channel's members for the keys, as for any record. Nothing for a route that is not an
    /// app's in a workspace.
    pub(super) fn tell_tree_records(
        &self,
        channel_id: &str,
        tx: &mpsc::UnboundedSender<ContextUpdate>,
    ) {
        let route = CrdtRoute::from_channel_key(channel_id);
        if route.app_id.is_empty()
            || !route.document_id.is_empty()
            || !CrdtRoute::is_addressable(&route.cluster_id)
        {
            return;
        }
        let Some(membership) = self.membership.as_ref() else {
            return;
        };
        let mut kept: Vec<String> = membership
            .app_records(&route.cluster_id, &route.app_id)
            .into_iter()
            .filter(|record| {
                collab_types::document::DocumentId::parse(record)
                    .and_then(|id| id.tree())
                    .is_some()
            })
            .collect();
        kept.sort();
        kept.dedup();
        if !kept.is_empty() {
            let _ = tx.send(ContextUpdate::ResourcesArrived(kept));
        }
    }
    /// The records local app windows hold, by the window instance each shows:
    /// what each window shows, known as soon as its app opens a record, before
    /// anyone points in it.
    ///
    /// A window names itself: its app subscribes the window's own route
    /// (`continuation:<tab>`, where the app speaks to the session about that
    /// window), so the connection carrying it is that window's, however the
    /// app came to be connected (a window the session connects for it, or the
    /// launcher handing the app its own). The instance the shell recorded for
    /// a connection it made itself answers for a window that names none.
    pub fn window_resources(&self) -> Vec<(u64, CrdtRoute)> {
        let Ok(instances) = self.window_instances.lock().map(|windows| windows.clone()) else {
            return Vec::new();
        };
        let Ok(channels) = self.channels.lock() else {
            return Vec::new();
        };
        let mut named = instances;
        for (key, subscribers) in channels.iter() {
            let route = CrdtRoute::from_channel_key(key);
            let Some(tab) = continuation_tab(&route) else {
                continue;
            };
            for sub in &subscribers.context {
                named.insert(sub.peer_id, tab);
            }
        }
        let mut held: Vec<(u64, CrdtRoute)> = channels
            .iter()
            .flat_map(|(key, subscribers)| {
                subscribers.context.iter().filter_map(|sub| {
                    let instance = *named.get(&sub.peer_id)?;
                    let route = CrdtRoute::from_channel_key(key);
                    (!route.app_id.is_empty() && continuation_tab(&route).is_none())
                        .then_some((instance, route))
                })
            })
            .collect();
        held.sort_by_key(|(instance, route)| (*instance, route.channel_key()));
        held.dedup();
        held
    }

    /// The connection of the local app window `instance`, while it is
    /// connected: the ones it named as its own, and the one the shell recorded
    /// for a connection it made. The lowest when a window holds more than one.
    pub fn window_peer(&self, instance: u64) -> Option<u64> {
        let windows = self.window_instances.lock().ok()?.clone();
        // A window that named itself on its own route is its connection, as
        // [`Self::window_resources`] reads it.
        let named: Vec<u64> = self
            .channels
            .lock()
            .ok()?
            .iter()
            .filter(|(key, _)| {
                continuation_tab(&CrdtRoute::from_channel_key(key)) == Some(instance)
            })
            .flat_map(|(_, subscribers)| subscribers.context.iter().map(|sub| sub.peer_id))
            .collect();
        windows
            .iter()
            .filter(|(_, at)| **at == instance)
            .map(|(peer, _)| *peer)
            .chain(named)
            .min()
    }

    /// The local app window whose connection is `peer_id`, while it is connected: the one the
    /// shell recorded for a connection it made, or a window that named itself on its own route.
    pub(super) fn window_of_peer(&self, peer_id: u64) -> Option<u64> {
        let instance = self.window_instances.lock().ok()?.get(&peer_id).copied();
        if instance.is_some() {
            return instance;
        }
        self.channels
            .lock()
            .ok()?
            .iter()
            .find_map(|(key, subscribers)| {
                subscribers
                    .context
                    .iter()
                    .any(|sub| sub.peer_id == peer_id)
                    .then(|| continuation_tab(&CrdtRoute::from_channel_key(key)))
                    .flatten()
            })
    }

    /// Stand in for the launcher's handoff naming `peer_id` the connection
    /// of the window the shell launched as `instance`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn bind_window_instance_for_test(&self, peer_id: u64, instance: u64) {
        if let Ok(mut windows) = self.window_instances.lock() {
            windows.insert(peer_id, instance);
        }
        self.windows_changed();
    }

    /// Whether a local app window has exactly `route`'s record open.
    pub fn holds_route(&self, route: &CrdtRoute) -> bool {
        self.channels.lock().is_ok_and(|channels| {
            channels
                .get(&route.channel_key())
                .is_some_and(|subscribers| !subscribers.context.is_empty())
        })
    }
}

/// Send one session-local context frame to every context subscriber of
/// `channels` but `except`. Answers whether a subscriber that went away was
/// let go, so what the windows here hold was re-read by its caller.
pub(super) fn context_frame<'a>(
    channels: impl Iterator<Item = &'a mut ChannelSubscribers>,
    except: u64,
    env: &ContextUpdate,
) -> bool {
    let mut pruned = false;
    for subs in channels {
        let before = subs.context.len();
        subs.context.retain(|sub| {
            if sub.peer_id == except {
                return true;
            }
            sub.tx.send(env.clone()).is_ok()
        });
        pruned |= subs.context.len() != before;
    }
    pruned
}

impl super::InvocationEnvelope {}

/// The tab a window's own route names (`continuation:<tab>`): the window a
/// connection carrying it is, as its app says.
fn continuation_tab(route: &CrdtRoute) -> Option<u64> {
    let tab = route.document_id.strip_prefix("continuation:")?;
    tilo_failure::ignored!(
        "a route that says `continuation:` names no window unless a tab number follows",
        tab.parse().ok()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    tilo_test_env::scenario! {
        fn a_windows_records_are_known_by_its_instance;

        phase the_records_an_app_window_holds_are_known_by_its_window_instance;
        // A window's records are known by the window instance its app was
        // launched for, from when it opens them until it disconnects; each
        // window of one app has its own connection and instance; an app
        // launched for no window instance names no window.
        {
            use crate::collab_broker::FanoutState;
            use crate::collab_outbound::PeerPublisher;
            use std::sync::Arc;
            let fanout = Arc::new(FanoutState::new());
            let (state, _bridge_rx) = super::super::AppBrokerState::new(
                &fanout,
                PeerPublisher::disabled(),
                None,
                None,
            );
            let note = CrdtRoute::record("so.tilo.notes", "workspace-1", "note-1");
            let other = CrdtRoute::record("so.tilo.sheets", "workspace-1", "budget");
            state.ensure_channel(&note.channel_key());
            state.ensure_channel(&other.channel_key());
            state.window_instances.lock().unwrap().insert(2, 77);
            let second = CrdtRoute::record("so.tilo.notes", "workspace-1", "note-2");
            state.ensure_channel(&second.channel_key());
            state.window_instances.lock().unwrap().insert(4, 78);
            let _note = state.subscribe_context(&note.channel_key(), 2, None);
            let _other = state.subscribe_context(&other.channel_key(), 3, None);
            let _second = state.subscribe_context(&second.channel_key(), 4, None);
            assert_eq!(state.window_resources(), [(77, note.clone()), (78, second)]);
            assert_eq!(
                state.window_peer(78),
                Some(4),
                "where an action for it goes"
            );
            assert_eq!(state.window_peer(79), None, "no window of that instance");
            state.remove_connection(4);
            assert_eq!(state.window_peer(78), None, "not once it closed");
            assert_eq!(state.window_resources(), [(77, note)], "a window closed");
            state.remove_connection(2);
            assert!(state.window_resources().is_empty(), "gone with its app");
        }

        phase a_window_that_names_itself_is_known_by_the_tab_it_says;
        // A window whose app was handed its own connection names itself: the
        // route it speaks to the session about the window on carries its tab, so
        // its records are still known by the window that shows them — and that
        // route is never taken for what it shows.
        {
            use crate::collab_broker::FanoutState;
            use crate::collab_outbound::PeerPublisher;
            use std::sync::Arc;
            let fanout = Arc::new(FanoutState::new());
            let (state, _bridge_rx) = super::super::AppBrokerState::new(
                &fanout,
                PeerPublisher::disabled(),
                None,
                None,
            );
            let note = CrdtRoute::record("so.tilo.notes", "workspace-1", "note-1");
            let window = CrdtRoute::record("so.tilo.notes", "workspace-1", "continuation:91");
            state.ensure_channel(&note.channel_key());
            state.ensure_channel(&window.channel_key());
            let _note = state.subscribe_context(&note.channel_key(), 5, None);
            let _window = state.subscribe_context(&window.channel_key(), 5, None);
            assert_eq!(
                state.window_resources(),
                [(91, note)],
                "the record its window shows, by the tab it named"
            );
            assert_eq!(
                state.window_peer(91),
                Some(5),
                "where an action for it goes"
            );
        }
    }

    /// A workspace kept here whose documents are `records`, each `(app, record)`.
    struct Holding(Vec<(&'static str, String)>);

    impl crate::services::WorkspaceAuthority for Holding {
        fn with_tree(
            &self,
            read: &mut dyn FnMut(&tilo_desktop_model::Layout),
        ) -> Result<(), String> {
            read(&tilo_desktop_model::Layout::default());
            Ok(())
        }

        fn app_records(&self, workspace: &str, app: &str) -> Vec<String> {
            if workspace != uuid::Uuid::from_u128(7).to_string() {
                return Vec::new();
            }
            self.0
                .iter()
                .filter(|(of, _)| *of == app)
                .map(|(_, record)| record.clone())
                .collect()
        }
    }

    /// A device joined a workspace whose chat already had messages: the workspace replayed the
    /// chat's parts before any Chat window ran here, or the device restarted holding them. The
    /// Chat window that opens later is told the parts exist as it subscribes, so it holds them
    /// and reads what was posted before; a window of another app or workspace is not told, nor
    /// is a record of no tree, nor a subscriber of one record.
    #[test]
    fn a_window_that_subscribes_later_learns_the_tree_records_its_workspace_holds() {
        use std::sync::Arc;
        let chat = tilo_app_id::apps::CHAT;
        let messages = collab_types::document::DocumentId::derived(
            "messages",
            &collab_types::document::DocumentId::workspace_default(),
        );
        let part = |index: u64| messages.part(index).to_string();
        let note_child = collab_types::document::DocumentId::for_tab(7)
            .child("a")
            .unwrap()
            .to_string();
        let holding = Holding(vec![
            (chat, part(1)),
            (chat, part(0)),
            (chat, messages.to_string()),
            ("so.tilo.notes", note_child.clone()),
        ]);
        let state = super::super::AppBrokerState::test_state_only(
            Some(Arc::new(holding)),
            crate::services::ProcessServices::default(),
        );
        let workspace = uuid::Uuid::from_u128(7).to_string();
        let elsewhere = uuid::Uuid::from_u128(8).to_string();
        let told = |route: CrdtRoute, peer: u64| {
            let mut window = state.subscribe_context(&route.channel_key(), peer, None);
            std::iter::from_fn(|| window.try_recv().ok())
                .filter_map(|update| match update {
                    ContextUpdate::ResourcesArrived(records) => Some(records),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            told(CrdtRoute::app(chat, &workspace), 1),
            [vec![part(0), part(1)]]
        );
        assert_eq!(
            told(CrdtRoute::app("so.tilo.notes", &workspace), 2),
            [vec![note_child]],
            "another app's tree is its own"
        );
        assert!(
            told(CrdtRoute::app(chat, &elsewhere), 3).is_empty(),
            "another workspace"
        );
        assert!(
            told(CrdtRoute::record(chat, &workspace, part(0)), 4).is_empty(),
            "a record's subscriber is no app window"
        );
    }
}
