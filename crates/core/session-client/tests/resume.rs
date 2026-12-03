//! A browser that reconnects — a new session, or a restarted host — resumes
//! each workspace from the host-authenticated position it last received: the host
//! replays only what it missed instead of the workspace's retained history.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::significant_drop_tightening,
    reason = "in a test these are the assertion, not a hazard; the host lives as long as the phase that uses it"
)]

use automerge::AutoCommit;
use collab_types::{DocumentMutation, DocumentRoute};
use tilo_server_protocol::workspaces::WorkspacesRequest;
use tilo_session_client::{Cmd, Event, Events, Link, Outbox};
use tilo_user_identity::{DeviceCapabilities, UserIdentity};

use crate::support::{
    HostSettings, enrol, hears, holds, person_of, ready, restart_host, route, say, set_field,
    start_host_serving, start_peer, wait_for,
};

/// How many members' writes `events` say landed.
fn count_landed(events: &[Event]) -> usize {
    events
        .iter()
        .filter(|event| {
            matches!(event, Event::Landed { author: Some(author), .. } if !crate::support::is_host(author))
        })
        .count()
}

/// Wait until `heard` has said `count` members' writes landed, and answer
/// every event it said meanwhile. The session tells a landing after the replica
/// took the write in, so a replica read alone can be had before the session has
/// told what it holds.
async fn landings(heard: &Events, count: usize) -> Vec<Event> {
    let mut events = Vec::new();
    wait_for("the session to tell each landing", || {
        events.extend(heard.drain());
        let landed = count_landed(&events);
        async move { (landed >= count).then_some(()) }
    })
    .await;
    events
}

/// Wait until `peer`'s session has reached its host's administration: the host
/// answers its list request. The session takes the request only after the
/// commands given before it, and the answer says the host served it, so a
/// reconnect asked for after this starts from a session that is up.
async fn settled(peer: &Link) {
    let answer = peer.ask_workspaces(WorkspacesRequest::List).unwrap();
    tilo_test_env::within("the host to answer the page", answer)
        .await
        .unwrap()
        .unwrap();
}

/// The record the markers are published into: nothing else is written there,
/// so a landing on it is the marker the caller just made.
fn marker_route() -> DocumentRoute {
    DocumentRoute {
        app_id: "so.tilo.notes".into(),
        cluster_id: crate::support::WORKSPACE.into(),
        document: "marker".into(),
    }
}

/// Wait for `peer` to be ready on a fresh session.
async fn resumed(peer: &Link) {
    wait_for("the new session", || {
        let ready = peer.snapshot().phase == "ready"
            && peer.status().workspaces.values().all(|ready| *ready);
        async move { ready.then_some(()) }
    })
    .await;
}

/// Have `author` publish `marker` into the marker record and answer how many
/// writes landed in `peer`'s replica before it: the workspace delivers in
/// commit order, so anything replayed on the new session arrives ahead of it.
///
/// The answer is taken once `peer`'s session says the marker landed, never once
/// its replica holds it. The session tells a landing after the replica took the
/// write in, so only that event says every write sent before the marker was
/// told too: a replica read sees the marker while the session may still have
/// landings to tell, and a reconnect cut short in between would count the ones
/// already told and miss the rest.
async fn before_marker(
    peer: &Link,
    heard: &Events,
    author: &Link,
    markers: &mut AutoCommit,
    marker: &str,
) -> usize {
    author
        .write(marker_route(), &say(markers, person_of(author), marker))
        .unwrap();
    hears(peer, &marker_route(), marker).await;
    let mut events = Vec::new();
    wait_for("the marker to land in the session", || {
        events.extend(heard.drain());
        let marker_landed = events.iter().any(|event| {
            matches!(event, Event::Landed { route, author: Some(author) }
                if *route == marker_route() && !crate::support::is_host(author))
        });
        async move { marker_landed.then_some(()) }
    })
    .await;
    events
        .iter()
        .filter(|event| {
            matches!(event, Event::Landed { route, author: Some(author) }
                if !crate::support::is_host(author) && *route != marker_route())
        })
        .count()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_reconnect_resumes_after_the_last_position_instead_of_replaying_history() {
    const HISTORY: usize = 100;
    let (root, _) = UserIdentity::generate("Ada", 1);
    let host_device = enrol(&root, "home-server", DeviceCapabilities::member());
    let author = enrol(&root, "browser", DeviceCapabilities::member());
    let observer = enrol(&root, "phone", DeviceCapabilities::member());
    let state = tempfile::tempdir().unwrap();
    // The restarted host comes up at the ports the kernel picks, its
    // identity the one its pages hold, through the server they reach it at.
    let host = start_host_serving(
        &root,
        &host_device,
        state.path(),
        "127.0.0.1:0".parse().unwrap(),
        HostSettings::default(),
    )
    .await;

    let author = start_peer(
        host.iroh(),
        author.cert,
        host_device.cert.clone(),
        author.key,
    );
    let observer = start_peer(
        host.iroh(),
        observer.cert,
        host_device.cert.clone(),
        observer.key,
    );
    let observer_heard = observer.events();
    author
        .join_placed(crate::support::WORKSPACE, "Workspace")
        .unwrap();
    observer
        .join_placed(crate::support::WORKSPACE, "Workspace")
        .unwrap();
    observer.send(Cmd::OpenRoute(route())).unwrap();
    ready(&[&author, &observer]).await;

    let mut doc = AutoCommit::new();
    let mut markers = AutoCommit::new();
    set_field(
        &mut doc,
        person_of(&author),
        "note",
        "seed",
        vec![1_u8; 4096],
    );
    author
        .write(route(), &DocumentMutation::Snapshot(doc.save()))
        .unwrap();
    for index in 0..HISTORY {
        set_field(
            &mut doc,
            person_of(&author),
            "note",
            &format!("h{index}"),
            vec![u8::try_from(index % 250).unwrap(); 4096],
        );
        author
            .write(
                route(),
                &DocumentMutation::Incremental(doc.save_incremental()),
            )
            .unwrap();
    }
    crate::support::durable(&author).await;
    holds(&observer, &route(), &doc).await;
    settled(&observer).await;
    let said = landings(&observer_heard, HISTORY + 1).await;
    assert_eq!(count_landed(&said), HISTORY + 1);

    // A new session: nothing retained is replayed.
    settled(&observer).await;
    observer.send(Cmd::Reconnect).unwrap();
    resumed(&observer).await;
    let replayed = before_marker(&observer, &observer_heard, &author, &mut markers, "after").await;
    assert_eq!(replayed, 0, "replayed {replayed} documents");

    // A restarted host honours positions it issued before, and replays what
    // was committed while the observer was away.
    drop(host.web);
    host.server.shutdown().await;
    let host = restart_host(&root, &host_device, state.path()).await;
    author.send(Cmd::Reconnect).unwrap();
    ready(&[&author]).await;
    author
        .write(route(), &say(&mut doc, person_of(&author), "missed"))
        .unwrap();
    let receipt = author.barrier().unwrap();
    wait_for("the missed edit to be durable", || async {
        receipt.try_recv().ok()
    })
    .await
    .unwrap();
    // The observer reconnects to the restarted host on its own; this only
    // cuts its backoff short. A forced reconnect instead could drop a session
    // that already resumed before it read the position covering the edit,
    // and have the edit sent twice.
    observer.send(Cmd::Retry).unwrap();
    resumed(&observer).await;
    let replayed = before_marker(&observer, &observer_heard, &author, &mut markers, "back").await;
    assert_eq!(replayed, 1, "only the edit made while away is replayed");
    hears(&observer, &route(), "missed").await;

    // A peer without a position (a fresh page) still gets everything.
    let fresh = enrol(&root, "tablet", DeviceCapabilities::member());
    let fresh = start_peer(host.iroh(), fresh.cert, host_device.cert.clone(), fresh.key);
    let fresh_heard = fresh.events();
    fresh
        .join_placed(crate::support::WORKSPACE, "Workspace")
        .unwrap();
    fresh.send(Cmd::OpenRoute(route())).unwrap();
    holds(&fresh, &route(), &doc).await;
    settled(&fresh).await;
    let said = landings(&fresh_heard, HISTORY + 4).await;
    assert_eq!(count_landed(&said), HISTORY + 4);
}
