//! Another device's writes the workspaces here took in, handed to the windows of the local apps
//! that show them. The workspace's admission (`tilo_peer_state::StatePeer`) decides each write:
//! its signature, its time, its route, its seal and its place in the log. A window reads the
//! record from the workspace's store, so this only tells it the record moved, and a write the
//! store did not take in shows nothing.
use crate::collab_broker::FanoutState;
use crate::route::CrdtRoute;
use runtime_collab::event::CollabEvent;
use std::sync::Arc;
use tilo_workspace_service::workspaces::{AdmittedWrite, Workspaces};

/// The app record `write` changed: `None` for a write of anything but an app's record.
#[must_use]
pub fn route_of(write: &AdmittedWrite) -> Option<CrdtRoute> {
    let neighbour_wire::NeighbourMsg::AppDocument {
        app_id,
        document_id,
        ..
    } = write.message.as_ref()
    else {
        return None;
    };
    Some(CrdtRoute::record(
        app_id,
        write.workspace.to_string(),
        document_id,
    ))
}

/// Follow every write of another device the workspaces of `workspaces` take in, from now on:
/// the route of each app record's write is handed to `deliver`, and `lagged` is told when writes
/// went by unheard, so what waits for one reads again. Run the answer on the runtime the
/// embedder's apps are served on.
pub fn follow_admitted_writes(
    workspaces: &Workspaces,
    mut deliver: impl FnMut(CrdtRoute) + Send + 'static,
    mut lagged: impl FnMut() + Send + 'static,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let mut writes = workspaces.admitted_writes();
    async move {
        loop {
            match writes.recv().await {
                Ok(write) => {
                    if let Some(route) = route_of(&write) {
                        deliver(route);
                    }
                }
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => lagged(),
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}

/// Follow, from now on, every write of another device the workspaces of `workspaces` take in
/// ([`follow_admitted_writes`]) and every record of theirs whose reach moved
/// ([`follow_reach`]): the windows of `fanout` are told each ([`deliver`]). Run the answer on the
/// runtime the embedder's apps are served on.
pub fn follow_workspace_writes(
    workspaces: &Workspaces,
    fanout: Arc<FanoutState>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let reach = follow_reach(workspaces, Arc::clone(&fanout));
    let writes = follow_admitted_writes(
        workspaces,
        move |route| deliver(&fanout, &route),
        || {
            tracing::warn!(
                "writes of other devices went by unheard; their windows read them when they next move"
            );
        },
    );
    async move {
        tokio::join!(reach, writes);
    }
}

/// Follow each record of the workspaces of `workspaces` whose reach moved, from now on: one of this
/// device's writes of it went out, was taken in by another device that keeps the workspace, or was
/// refused. The app's windows are told the record moved, as when another device writes it, and a
/// view that read `reach(r)` of it reads it again. A receiver that fell behind says how many
/// moves it missed; those records' views read their reach again when they next move. Run the
/// answer on the runtime the embedder's apps are served on.
pub fn follow_reach(
    workspaces: &Workspaces,
    fanout: Arc<FanoutState>,
) -> impl std::future::Future<Output = ()> + Send + 'static {
    let mut moved = workspaces.reach_moved();
    async move {
        loop {
            match moved.recv().await {
                Ok(moved) => tell_records_moved(
                    &fanout,
                    &CrdtRoute::record(&moved.app, moved.workspace.to_string(), &moved.record),
                    moved.items,
                    moved.by,
                ),
                Err(tokio::sync::broadcast::error::RecvError::Lagged(missed)) => {
                    tracing::warn!(
                        missed,
                        "records whose reach moved went by unheard; their views read it again when they next move"
                    );
                }
                Err(tokio::sync::broadcast::error::RecvError::Closed) => return,
            }
        }
    }
}

/// Tell the windows of this device that another device wrote the record on `route`: the
/// workspace's admission decided the write, so this never decides it again. A window
/// open on the record reads it again; a record of a tree is announced to the app's windows, which
/// open it; and the windows of the apps that show the record are told it moved.
pub fn deliver(fanout: &FanoutState, route: &CrdtRoute) {
    fanout.record_changed(route);
    announce_document(fanout, route);
    // Another device's write arrives as the record's changes, which name no resource: anything
    // of the record may have moved.
    tell_records_moved(fanout, route, None, None);
}

/// Tell a window open on the app that a peer wrote a record of one of its trees (a chain's next
/// part, a container's child): a window that holds the workspace's documents may keep no part of
/// that tree yet, so nothing else brings the record to it. Told on every write, which a window
/// that holds the record already takes as the nothing it is. A window opened later learns the
/// same records as it subscribes, from what the workspace holds
/// ([`crate::services::WorkspaceAuthority::app_records`]).
fn announce_document(fanout: &FanoutState, route: &CrdtRoute) {
    if collab_types::document::DocumentId::parse(&route.document_id)
        .is_none_or(|record| record.tree().is_none())
    {
        return;
    }
    fanout.fanout_to_route(
        &CollabEvent::ResourcesArrived {
            records: vec![route.document_id.clone()],
        },
        u64::MAX,
        &CrdtRoute::app(route.app_id.clone(), route.cluster_id.clone()),
    );
}

/// Tell the app's windows that the record on `route` moved: the resources `items` of it, or
/// anything of it when `None`. A window that holds the record's document applies the op as it
/// arrives; a window that keeps no document of its own, whose views read the store a resource at
/// a time (a tilolang app's window), reads again what it read of the resources named and of no
/// other. Sent on the app's route, which every window of the app is joined on, whether or not it
/// already opened the record, and on the route of each app whose surface reads the app's kinds;
/// but to the connection `by`, which made the write and holds it.
fn tell_records_moved(
    fanout: &FanoutState,
    route: &CrdtRoute,
    items: Option<Vec<collab_types::store::MovedItem>>,
    by: Option<u64>,
) {
    if route.app_id.is_empty() || route.document_id.is_empty() {
        // A route that names no app or no record carries the app's own document, which its
        // windows apply themselves: no store a window reads holds it.
        return;
    }
    let moved = CollabEvent::RecordsMoved {
        records: vec![collab_types::store::MovedRecord {
            record: route.document_id.clone(),
            items,
        }],
    };
    // The windows of the apps that read the record's kinds show it too: the Assistant's window
    // on Chat's conversation reads it again when Chat writes to it.
    let readers = collab_types::app_surface::readers_of(&route.app_id);
    for app in std::iter::once(route.app_id.clone()).chain(readers) {
        fanout.fanout_to_route(
            &moved,
            by.unwrap_or(u64::MAX),
            &CrdtRoute::app(app, route.cluster_id.clone()),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use runtime_collab::wire::ContextUpdate;
    use tokio::sync::mpsc::UnboundedReceiver;

    /// The workspace every fixture writes in, by the id a workspace is known by.
    const WORKSPACE: &str = "6f1c2b9e-1c1f-4f0e-9a51-3c4d5e6f7a8b";

    /// What `window` was told so far: the records each `RecordsMoved` and each
    /// `ResourcesArrived` named, and how often its record changed.
    fn told(window: &mut UnboundedReceiver<ContextUpdate>) -> (Vec<String>, Vec<String>, usize) {
        let (mut moved, mut arrived, mut changed) = (Vec::new(), Vec::new(), 0_usize);
        while let Ok(update) = window.try_recv() {
            match update {
                ContextUpdate::RecordsMoved(records) => {
                    moved.extend(records.into_iter().map(|moved| moved.record));
                }
                ContextUpdate::ResourcesArrived(records) => arrived.extend(records),
                ContextUpdate::RecordChanged => changed = changed.saturating_add(1),
                _ => {}
            }
        }
        (moved, arrived, changed)
    }

    /// Another device's write of a record reaches the windows of its app: the app's window is
    /// told the record moved on every write and is told a record of a tree (a chat's next
    /// message) exists, which opens it; a window open on the record reads it again; a window of
    /// another workspace is told nothing.
    #[test]
    fn a_peer_written_record_reaches_the_apps_open_windows() {
        let chat = tilo_app_id::apps::CHAT;
        let part = collab_types::document::DocumentId::derived(
            "messages",
            &collab_types::document::DocumentId::workspace_default(),
        )
        .part(0)
        .to_string();
        let fanout = FanoutState::new();
        let broker = crate::collab_app_broker::AppBrokerState::test_state_only(
            None,
            crate::services::ProcessServices::default(),
        );
        fanout.attach_app_broker(Arc::clone(&broker));
        let elsewhere = uuid::Uuid::from_u128(8).to_string();
        let [mut window, mut record, mut other] = [
            CrdtRoute::app(chat, WORKSPACE),
            CrdtRoute::record(chat, WORKSPACE, &part),
            CrdtRoute::app(chat, &elsewhere),
        ]
        .map(|route| {
            broker.ensure_channel(&route.channel_key());
            broker.watch_context(&route.channel_key(), u64::MAX - 1)
        });
        // What each subscriber was told as it subscribed.
        for subscriber in [&mut window, &mut record, &mut other] {
            told(subscriber);
        }

        deliver(&fanout, &CrdtRoute::record(chat, WORKSPACE, &part));
        deliver(&fanout, &CrdtRoute::record(chat, WORKSPACE, "root-note"));

        let (moved, arrived, _) = told(&mut window);
        assert_eq!(
            moved,
            [part.clone(), "root-note".to_owned()],
            "every write moves its record"
        );
        assert_eq!(arrived, [part], "only a record of a tree is announced");
        assert_eq!(told(&mut record).2, 1, "the record's window reads it again");
        assert_eq!(
            told(&mut other),
            (Vec::new(), Vec::new(), 0),
            "another workspace"
        );
    }

    /// A write to an app's record is told to the windows of the apps that read its kinds, as to
    /// its own app's windows: a window showing another app's records reads them again. An app
    /// that reads none of them is not told.
    #[test]
    fn a_moved_record_is_told_to_the_windows_of_the_apps_that_read_it() {
        collab_types::app_surface::register_package(
            "test.moved-chat",
            br#"{"resources":[{"kind":"test.moved-chat.Direct","label":"Direct","version":1}]}"#,
        );
        collab_types::app_surface::register_package(
            "test.moved-reader",
            br#"{"reads":["test.moved-chat.Direct"],"resources":[]}"#,
        );
        collab_types::app_surface::register_package(
            "test.moved-other",
            br#"{"resources":[{"kind":"test.moved-other.Note","label":"Note","version":1}]}"#,
        );
        let fanout = FanoutState::new();
        let broker = crate::collab_app_broker::AppBrokerState::test_state_only(
            None,
            crate::services::ProcessServices::default(),
        );
        fanout.attach_app_broker(Arc::clone(&broker));
        let [owner, reader, other] = [
            (1, "test.moved-chat"),
            (2, "test.moved-reader"),
            (3, "test.moved-other"),
        ]
        .map(|(peer, app)| {
            let channel = CrdtRoute::app(app, WORKSPACE).channel_key();
            broker.ensure_channel(&channel);
            broker.watch_context(&channel, peer)
        });
        tell_records_moved(
            &fanout,
            &CrdtRoute::record("test.moved-chat", WORKSPACE, "conversations"),
            None,
            None,
        );
        let told = |mut window: tokio::sync::mpsc::UnboundedReceiver<
            runtime_collab::wire::ContextUpdate,
        >| {
            std::iter::from_fn(|| window.try_recv().ok()).any(|update| {
                matches!(
                    update,
                    runtime_collab::wire::ContextUpdate::RecordsMoved(records)
                        if records.iter().any(|moved| moved.record == "conversations")
                )
            })
        };
        assert!(told(owner), "the app's own window");
        assert!(told(reader), "the window of an app that reads its kinds");
        assert!(!told(other), "the window of an app that reads none of them");
    }
}
