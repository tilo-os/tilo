//! A desktop's capture and playout through the live session its device's daemon holds: the
//! desktop opens one link, the daemon carries it into the workspace's live session as the
//! device, seals what the desktop says and hands back what the session heard, opened.
//!
//! The link is an in-memory byte stream here; everything above it is the code a desktop and a
//! daemon run: the link's frames, its route, the admission preface, `moq-lite`, and the live
//! sessions' sealing. The relay is in-process and admits nobody by itself, as a device's own
//! relay takes the device that serves it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a failed unwrap in a test is its assertion"
)]

#[path = "support.rs"]
mod support;
use std::sync::{Arc, Mutex};
use support::{WORKSPACE, addr, endpoint, keys, scope};

use key_group::ContentKeys;
use tilo_live::grant;
use tilo_live::link::Toward;
use tilo_live::link_call::Call;
use tilo_live::live::{Namespace, Track};
use tilo_live::live_session::{Join, LiveError, LiveSession};
use tilo_live::relay::{
    Admission, AuthorizationStatus, Denied, Direction, Peer, Relay, RelayAuthority,
    SessionAuthorization,
};
use tilo_live::roster::Roster;

const DAEMON: [u8; 32] = [1; 32];
const PEER: [u8; 32] = [2; 32];

/// Both sessions are local. The peer may watch just the daemon's first page,
/// so asking for it exercises the whole demand path through the desktop link.
fn local_relay() -> Relay {
    struct Local;
    impl RelayAuthority for Local {
        fn admit<'a>(&'a self, _peer: Peer, _proof: &'a [u8]) -> Admission<'a> {
            Box::pin(std::future::ready(Err(Denied)))
        }
        fn page(&self, viewer: &Namespace, publisher: &Namespace, tab: u64) -> bool {
            tab == 1
                && viewer == &Namespace::new(&scope(), PEER)
                && publisher == &Namespace::new(&scope(), DAEMON)
        }
    }
    Relay::new(Arc::new(Local))
}

fn joined(relay: &Relay, device: [u8; 32], keys: &ContentKeys) -> LiveSession {
    LiveSession::local(
        relay,
        &Join {
            scope: scope(),
            device,
            keys: keys.clone().into(),
            roster: Roster::new([DAEMON, PEER]),
            publish: true,
            presence: true,
        },
    )
    .unwrap()
}

/// A presence frame a device says, encoded as its track carries it.
fn said(text: &str) -> Vec<u8> {
    collab_types::presence::Presence::desktop(
        WORKSPACE,
        collab_types::presence::Payload::Status {
            text: text.to_owned(),
            automatic: false,
        },
    )
    .encode()
    .unwrap()
}

/// `probe`'s answer as soon as it has one, for a moment at most.
async fn until<T>(mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..500 {
        if let Some(value) = probe() {
            return Some(value);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    None
}

tilo_test_env::scenario! {
    fn a_desktops_capture_and_hearing_go_through_the_live_session_its_daemon_holds;

    phase what_the_desktop_says_is_heard_by_a_peer_as_the_device_and_the_other_way;
    {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let relay = local_relay();
            let keys = keys();
            let daemon = Arc::new(joined(&relay, DAEMON, &keys));
            let peer = Arc::new(joined(&relay, PEER, &keys));
            // The daemon side of each link: the desktop opens one, and the daemon serves it
            // into the live session it holds.
            let serving = Arc::clone(&daemon);
            let open = move || {
                let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
                let serving = Arc::clone(&serving);
                tokio::spawn(async move {
                    // The link opens with where it goes; the daemon takes it into the live
                    // session it holds for that workspace.
                    let (mut reader, writer) = theirs.into_split();
                    let Ok(_toward) = tilo_live::link::read_route(&mut reader).await else {
                        return;
                    };
                    let session =
                        tilo_live::link::Session::new(reader, writer, tilo_live::link::End::Listener);
                    let _ = tilo_live::link_call::serve(session, serving).await;
                });
                Box::pin(async move {
                    let (reader, writer) = ours.into_split();
                    Ok((
                        Box::new(reader) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
                        Box::new(writer) as Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
                    ))
                }) as tilo_live::link::Opening
            };
            let call = Call::open(open, WORKSPACE.to_owned(), DAEMON).await.unwrap();

            // The peer says itself: the daemon opens it and hands it over the link.
            peer.publish_burst(Track::Presence, &[(1, &said("here"))])
                .unwrap();
            // The desktop hears it through the link.
            let heard = until(|| {
                call.try_recv()
                    .filter(|heard| heard.track == Track::Presence && heard.sender == PEER)
            })
            .await
            .expect("the desktop hears the peer through its daemon");
            assert!(
                collab_types::presence::Presence::decode(&heard.body).is_some(),
                "what the daemon handed back opens as the presence it was"
            );

            // The desktop's presence is the daemon's to say: the link carries none of it.
            assert!(matches!(
                call.publish(Track::Presence, 2, &said("drawing")),
                Err(tilo_live::live_session::LiveError::Invalid)
            ));

            // What the desktop is doing it says itself: the daemon seals it as the device, and
            // the peer hears the device say it.
            call.publish(Track::Activity, 2, &said("drawing")).unwrap();
            let heard = until(|| {
                let mut heard = None;
                while let Some(object) = peer.try_recv() {
                    if object.track == Track::Activity && object.sender == DAEMON {
                        heard = Some(object);
                    }
                }
                heard
            })
            .await
            .expect("the peer hears the desktop as the device");
            assert!(collab_types::presence::Presence::decode(&heard.body).is_some());
        });
    }
}

/// The person's devices as their own scopes admit them: each certificate, by its key. A device of
/// another person is in no such list.
type Persons = Arc<std::collections::BTreeMap<[u8; 32], Vec<u8>>>;

/// Where each device answers.
type Addrs = Arc<Mutex<std::collections::BTreeMap<[u8; 32], iroh::EndpointAddr>>>;

/// The judgement a daemon's relay passes on its own scope: a grant for this device's scope, from a
/// device whose certificate is the one the person's record keeps for its key. It publishes its
/// own input there and reads nothing; only the device itself reads it, joined in-process.
struct OwnScope {
    own: [u8; 32],
    person: Persons,
}

impl RelayAuthority for OwnScope {
    fn admit<'a>(&'a self, peer: Peer, proof: &'a [u8]) -> Admission<'a> {
        let Peer(device) = peer;
        let admitted = grant::Native::parse(proof).filter(|grant| {
            grant.scope == own_scope(self.own).id()
                && self.person.get(&device) == Some(&grant.certificate)
        });
        let own = self.own;
        Box::pin(std::future::ready(match admitted {
            Some(_) => Ok(
                Arc::new(Publishes(Namespace::new(&own_scope(own), device).path()))
                    as Arc<dyn SessionAuthorization>,
            ),
            None => Err(Denied),
        }))
    }
}

/// A session that publishes its own input in a device's scope, and reads nothing there.
struct Publishes(String);

impl SessionAuthorization for Publishes {
    fn publication(&self) -> Option<&str> {
        Some(&self.0)
    }
    fn subscriptions(&self) -> &[String] {
        &[]
    }
    fn current(&self, direction: Direction, namespace: &str) -> bool {
        direction == Direction::Publish && namespace == self.0
    }
    fn status(&self, direction: Direction, namespace: &str) -> AuthorizationStatus {
        if self.current(direction, namespace) {
            AuthorizationStatus::Current
        } else {
            AuthorizationStatus::Denied
        }
    }
}

fn own_scope(device: [u8; 32]) -> tilo_live::scope::Scope {
    tilo_live::scope::Scope::device(WORKSPACE, device)
}

fn own_grant(device: [u8; 32], certificate: &[u8], epoch: u64) -> Vec<u8> {
    grant::Native::new(
        tilo_live::live::workspace_bytes(WORKSPACE).unwrap(),
        &own_scope(device).id(),
        epoch,
        certificate.to_vec(),
        Vec::new(),
    )
    .unwrap()
    .encode()
}

/// A device's daemon as it carries its desktop into the scopes of its person's devices: it joins
/// the scope as the device, sealed under the person's keys, and serves the desktop's link into it.
struct OwnDaemon {
    relay: Relay,
    endpoint: iroh::Endpoint,
    certificate: Vec<u8>,
    /// The person's own workspace's keys, which every device of theirs holds.
    keys: ContentKeys,
    person: Persons,
    addrs: Addrs,
    _router: iroh::protocol::Router,
}

impl OwnDaemon {
    fn device(&self) -> [u8; 32] {
        *self.endpoint.id().as_bytes()
    }

    async fn join(&self, device: [u8; 32]) -> Result<LiveSession, LiveError> {
        let own = self.device();
        let here = device == own;
        let join = Join {
            scope: own_scope(device),
            device: own,
            keys: self.keys.clone().into(),
            roster: if here {
                Roster::new(self.person.keys().copied().filter(|key| *key != own))
            } else {
                Roster::new([])
            },
            publish: !here,
            presence: false,
        };
        if here {
            return LiveSession::local(&self.relay, &join);
        }
        let addr = self.addrs.lock().unwrap().get(&device).cloned().unwrap();
        let dial = Arc::new(tilo_live::native::Iroh::new(self.endpoint.clone(), addr));
        LiveSession::join_within(
            dial,
            &own_grant(
                device,
                &self.certificate,
                tilo_live::frame::LiveKeys::from(self.keys.clone()).epoch(),
            ),
            join,
            std::time::Duration::from_secs(4),
        )
        .await
    }

    /// What opens one link of the desktop on this daemon's socket.
    fn links(self: &Arc<Self>) -> impl Fn() -> tilo_live::link::Opening + Send + Sync + 'static {
        let daemon = Arc::clone(self);
        move || {
            let daemon = Arc::clone(&daemon);
            let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
            tokio::spawn(async move {
                let (reader, writer) = theirs.into_split();
                let own = daemon.device();
                let _ = tilo_live::link::carry(
                    reader,
                    writer,
                    &daemon.relay,
                    &daemon.endpoint,
                    own,
                    Some(&*daemon),
                )
                .await;
            });
            Box::pin(async move {
                let (reader, writer) = ours.into_split();
                Ok((
                    Box::new(reader) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
                    Box::new(writer) as Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
                ))
            }) as tilo_live::link::Opening
        }
    }
}

impl tilo_live::link::Calls for OwnDaemon {
    fn carry<'a>(
        &'a self,
        _workspace: String,
        session: tilo_live::link::Session,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move { session.close(0, "no workspace here") })
    }

    fn carry_device<'a>(
        &'a self,
        device: [u8; 32],
        session: tilo_live::link::Session,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            match self.join(device).await {
                Ok(joined) => {
                    let _ = tilo_live::link_call::serve(session, Arc::new(joined)).await;
                }
                Err(_) => session.close(0, "the scope was not joined"),
            }
        })
    }
}

/// A daemon on `endpoint` whose own scope admits `person`'s devices.
fn own_daemon(
    endpoint: iroh::Endpoint,
    person: &Persons,
    addrs: &Addrs,
    (certificate, keys): (&[u8], &ContentKeys),
) -> Arc<OwnDaemon> {
    let own = *endpoint.id().as_bytes();
    let relay = Relay::new(Arc::new(OwnScope {
        own,
        person: Arc::clone(person),
    }));
    let served = relay.clone();
    let router = iroh::protocol::Router::builder(endpoint.clone())
        .accept(
            tilo_live::native::ALPN,
            tilo_live::native::handler(move |session: tilo_live::native::Session| {
                let relay = served.clone();
                async move { tilo_live::native::serve_on(&relay, session).await }
            }),
        )
        .spawn();
    addrs.lock().unwrap().insert(own, addr(&endpoint));
    Arc::new(OwnDaemon {
        relay,
        endpoint,
        certificate: certificate.to_vec(),
        keys: keys.clone(),
        person: Arc::clone(person),
        addrs: Arc::clone(addrs),
        _router: router,
    })
}

/// Send each event once, as a desktop does, without waiting for any of them to arrive.
async fn input(driving: &Call, driven: &Call, events: &[&str]) {
    for event in events {
        driving.publish(Track::Input, 0, event.as_bytes()).unwrap();
    }
    let mut received = Vec::new();
    let _ = until(|| {
        while let Some(heard) = driven.try_recv() {
            assert_eq!(
                (heard.sender, heard.track),
                (driving.device(), Track::Input)
            );
            received.push(String::from_utf8(heard.body).unwrap());
        }
        (received.len() >= events.len()).then_some(())
    })
    .await;
    assert_eq!(
        received, events,
        "each event reaches the desk once and in order"
    );
}

tilo_test_env::scenario! {
    fn a_persons_devices_reach_each_other_through_their_daemons_and_nobody_else_does;

    phase the_input_one_desktop_sends_another_of_the_persons_devices_is_heard_there_from_it;
    // Two devices of one person: the driving desktop opens a link toward the other device's
    // scope, its daemon joins it at the other device's relay and seals what the desktop sends; the
    // driven desktop reads its own scope through its daemon and hears it, opened, as from the
    // driving device. A device of another person is turned away at the relay.
    {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(4)
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async {
            let (laptop_end, desk_end, stranger_end) =
                (endpoint().await, endpoint().await, endpoint().await);
            let laptop_key = *laptop_end.id().as_bytes();
            let desk_key = *desk_end.id().as_bytes();
            let stranger_key = *stranger_end.id().as_bytes();
            let person: Persons = Arc::new(
                [
                    (laptop_key, b"laptop certificate".to_vec()),
                    (desk_key, b"desk certificate".to_vec()),
                ]
                .into(),
            );
            let addrs = Addrs::default();
            let (ours, someone_elses) = (keys(), keys());
            let laptop = own_daemon(laptop_end, &person, &addrs, (b"laptop certificate", &ours));
            let desk = own_daemon(desk_end, &person, &addrs, (b"desk certificate", &ours));
            let theirs: Persons = Arc::new([(stranger_key, b"stranger certificate".to_vec())].into());
            let stranger = own_daemon(
                stranger_end,
                &theirs,
                &addrs,
                (b"stranger certificate", &someone_elses),
            );

            let driven =
                Call::open_toward(desk.links(), Toward::Device { device: desk_key }, desk_key)
                    .await
                    .expect("the desk's desktop reads its own scope through its daemon");
            let driving =
                Call::open_toward(laptop.links(), Toward::Device { device: desk_key }, laptop_key)
                    .await
                    .expect("the laptop's daemon joins the desk's scope at the desk's relay");
            // A shortcut right as the link opens, then isolated events with no successor to
            // flush them, and another shortcut immediately behind a burst of pointer motion.
            let shortcut = ["Super down", "Tab down", "Tab up", "Super up"];
            input(&driving, &driven, &shortcut).await;
            input(&driving, &driven, &["A down"]).await;
            input(&driving, &driven, &["A up"]).await;
            let moves: Vec<_> = (0..64).map(|x| format!("pointer {x}")).collect();
            let mut burst: Vec<_> = moves.iter().map(String::as_str).collect();
            burst.extend(shortcut);
            input(&driving, &driven, &burst).await;

            // The desk reopens its link while the laptop is still publishing. None of the
            // previous keys, even the last release still at the relay, may be played again.
            drop(driven);
            let driven =
                Call::open_toward(desk.links(), Toward::Device { device: desk_key }, desk_key)
                    .await
                    .unwrap();
            input(&driving, &driven, &["B down", "B up"]).await;

            // A device of another person presents its own certificate and is turned away: its
            // daemon cannot join the desk's scope, and its desktop's link closes unopened.
            assert!(matches!(stranger.join(desk_key).await, Err(LiveError::Denied)));
            assert!(
                Call::open_toward(stranger.links(), Toward::Device { device: desk_key }, stranger_key)
                    .await
                    .is_err(),
                "another person's device opens no link into the desk's scope"
            );
            assert!(
                driven.try_recv().is_none(),
                "neither repeated input nor another person's input reached the desk"
            );
        });
    }
}

/// The desktop's opening: a socket pair whose serving end this test carries into `live`, as the
/// daemon does with the link a shell hands over.
fn opening_for(
    live: &Arc<LiveSession>,
) -> impl Fn() -> tilo_live::link::Opening + Send + Sync + 'static {
    let serving = Arc::clone(live);
    move || {
        let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
        let serving = Arc::clone(&serving);
        tokio::spawn(async move {
            let (mut reader, writer) = theirs.into_split();
            let Ok(_toward) = tilo_live::link::read_route(&mut reader).await else {
                return;
            };
            let session =
                tilo_live::link::Session::new(reader, writer, tilo_live::link::End::Listener);
            let _ = tilo_live::link_call::serve(session, serving).await;
        });
        Box::pin(async move {
            let (reader, writer) = ours.into_split();
            Ok((
                Box::new(reader) as Box<dyn tokio::io::AsyncRead + Unpin + Send>,
                Box::new(writer) as Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
            ))
        }) as tilo_live::link::Opening
    }
}

/// Changes reach the desktop through the watch the session bumps, with no clock to wait on.
///
/// The runtime's clock is paused and the polling loop never parks the runtime, so a task that
/// waited for a timer to deliver a change would time out here; the phase then asserts the paused
/// clock never moved. Heard objects and demand moves are proven clock-free. The state summary is
/// paced by design (`STATE_EVERY`), and is covered by the tests below instead.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn what_moves_reaches_the_desktop_without_a_clock() {
    let relay = local_relay();
    let keys = keys();
    let daemon = Arc::new(joined(&relay, DAEMON, &keys));
    let peer = Arc::new(joined(&relay, PEER, &keys));
    let call = Call::open(opening_for(&daemon), WORKSPACE.to_owned(), DAEMON)
        .await
        .unwrap();
    // After opening: whatever a link's opening needed may have moved the clock. What follows
    // must not.
    let started = tokio::time::Instant::now();

    // A heard object reaches the desktop as soon as it is queued.
    peer.publish_burst(Track::Presence, &[(1, &said("here"))])
        .unwrap();
    let heard = without_a_clock(|| {
        call.try_recv()
            .filter(|heard| heard.track == Track::Presence && heard.sender == PEER)
    })
    .await
    .expect("the desktop hears the peer with no clock to wait on");
    assert!(collab_types::presence::Presence::decode(&heard.body).is_some());

    // A demand the peer shows moves, and the desktop is told.
    let before = call.demand_revision();
    peer.show(DAEMON, &[Track::Page(1)]);
    without_a_clock(|| (call.demand_revision() != before).then_some(()))
        .await
        .expect("the desktop hears what anybody asks of it with no clock to wait on");
    assert_eq!(
        call.wanted_pages(),
        [1],
        "what the peer asked for is what the desktop reads"
    );

    assert_eq!(
        tokio::time::Instant::now(),
        started,
        "delivering these changes needed time to pass"
    );
}

/// `probe`'s answer as soon as it has one, letting the runtime's tasks run without advancing its
/// paused clock.
async fn without_a_clock<T>(mut probe: impl FnMut() -> Option<T>) -> Option<T> {
    for _ in 0..20_000 {
        if let Some(value) = probe() {
            return Some(value);
        }
        tokio::task::yield_now().await;
    }
    None
}

/// One link as the daemon serves it, against a peer that says itself on the relay. The relay is
/// returned beside them: it serves their routes, and a route neither holds yet — a peer showing a
/// track of the daemon, say — is made through it while it lives.
async fn call_and_peer() -> (Relay, Arc<LiveSession>, Arc<LiveSession>, Arc<Call>) {
    let relay = local_relay();
    let keys = keys();
    let daemon = Arc::new(joined(&relay, DAEMON, &keys));
    let peer = Arc::new(joined(&relay, PEER, &keys));
    let call = Call::open(opening_for(&daemon), WORKSPACE.to_owned(), DAEMON)
        .await
        .unwrap();
    (relay, daemon, peer, call)
}

/// An ungranted page cannot start capture even beside a page the peer can watch.
#[tokio::test(start_paused = true)]
async fn the_desktop_is_asked_only_for_the_page_its_peer_may_watch() {
    let (_relay, daemon, peer, call) = call_and_peer().await;
    peer.show(DAEMON, &[Track::Page(2), Track::Page(1)]);
    without_a_clock(|| call.wanted_pages().contains(&1).then_some(()))
        .await
        .expect("the allowed page reaches the desktop");
    settle().await;
    assert_eq!(daemon.wanted_pages(), [1]);
    assert_eq!(call.wanted_pages(), [1]);
}

/// Let every task the runtime holds run to rest, without moving its paused clock.
async fn settle() {
    for _ in 0..2_000 {
        tokio::task::yield_now().await;
    }
}

/// The least time between two state messages, as the link paces them.
const PACING: std::time::Duration = std::time::Duration::from_millis(250);

/// One pacing window of the link's clock: the tasks rest, the clock moves one window, and the
/// tasks run again.
async fn pass_a_window() {
    settle().await;
    tokio::time::advance(PACING).await;
    settle().await;
}

/// The last object of a burst reaches the desktop in a state message, not only in the queue the
/// state summarizes: the state said after a pacing sleep carries what the burst made.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn the_last_state_of_a_burst_reaches_the_desktop() {
    let (_relay, _daemon, peer, call) = call_and_peer().await;
    let heard_before = call.heard_total();
    peer.publish_burst(
        Track::Presence,
        &[(1, &said("one")), (2, &said("two")), (3, &said("three"))],
    )
    .unwrap();
    // The burst may arrive over more than one state, each paced: within a few windows the last
    // state says all three.
    for _ in 0..4 {
        pass_a_window().await;
        if call.presence_from().get(&PEER) == Some(&(3, 0)) {
            break;
        }
    }
    assert_eq!(
        call.presence_from().get(&PEER).copied(),
        Some((3, 0)),
        "no state after the last object said it; the desktop last heard {} of {}",
        call.heard_total(),
        heard_before.saturating_add(3)
    );
    assert!(
        call.heard_total() >= heard_before.saturating_add(3),
        "the state after the burst heard {} of the {} objects",
        call.heard_total(),
        heard_before.saturating_add(3)
    );
}

/// A session hearing many objects says its state no more often than one per pacing window,
/// however much it hears.
///
/// Every object the desktop receives wakes its callback once, and so does every state message;
/// with no demand asked for in the window, what was received beyond the heard objects is the
/// state messages. A state per move, unpaced, is what this guards against.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn states_say_no_more_than_one_per_pacing_window() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let (_relay, _daemon, peer, call) = call_and_peer().await;
    let messages = Arc::new(AtomicU64::new(0));
    {
        let messages = Arc::clone(&messages);
        call.set_wake(Arc::new(move || {
            messages.fetch_add(1, Ordering::Relaxed);
        }));
    }
    pass_a_window().await;
    while call.try_recv().is_some() {}
    let heard_before = call.heard_total();
    let messages_before = messages.load(Ordering::Relaxed);
    // A second of paused time, two objects every 10 ms: four pacing windows at most.
    let mut sequence = 1_u32;
    for _ in 0..100 {
        peer.publish_burst(
            Track::Presence,
            &[
                (sequence, &said("busy")),
                (sequence.saturating_add(1), &said("busy")),
            ],
        )
        .unwrap();
        sequence = sequence.saturating_add(2);
        settle().await;
        tokio::time::advance(std::time::Duration::from_millis(10)).await;
        while call.try_recv().is_some() {}
    }
    // The last window's state is said before the traffic stops being paced.
    pass_a_window().await;
    while call.try_recv().is_some() {}
    let heard = call.heard_total().saturating_sub(heard_before);
    let said = messages
        .load(Ordering::Relaxed)
        .saturating_sub(messages_before)
        .saturating_sub(heard);
    assert!(
        (1..=6).contains(&said),
        "the session said {said} states in four pacing windows over {heard} heard objects"
    );
}

/// An idle link says nothing to the desktop: a minute of its clock passes with no state, demand
/// or heard message. What runs on the link's own behalf wakes for none of it.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn an_idle_link_says_nothing_while_a_minute_passes() {
    use std::sync::atomic::{AtomicU64, Ordering};

    let (_relay, _daemon, _peer, call) = call_and_peer().await;
    settle().await;
    while call.try_recv().is_some() {}
    let messages = Arc::new(AtomicU64::new(0));
    {
        let messages = Arc::clone(&messages);
        call.set_wake(Arc::new(move || {
            messages.fetch_add(1, Ordering::Relaxed);
        }));
    }
    for _ in 0..60 {
        tokio::time::advance(std::time::Duration::from_secs(1)).await;
        settle().await;
        while call.try_recv().is_some() {}
    }
    assert_eq!(
        messages.load(Ordering::Relaxed),
        0,
        "an idle link said something while a minute passed"
    );
}

/// A demand of the device wakes what says demands, and an object heard does not: the demand task
/// waits on its own signal, not on every move of the session.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn demands_wait_on_demands_not_on_what_is_heard() {
    let (_relay, daemon, peer, call) = call_and_peer().await;
    let mut moves = daemon.demand_moves();
    moves.borrow_and_update();

    // A heard object reaches the desktop, and moves no demand.
    peer.publish_burst(Track::Presence, &[(1, &said("here"))])
        .unwrap();
    without_a_clock(|| {
        call.try_recv()
            .filter(|heard| heard.track == Track::Presence && heard.sender == PEER)
    })
    .await
    .expect("the desktop hears the peer");
    assert!(
        !moves.has_changed().unwrap(),
        "an object heard woke what says demands"
    );
    let before = call.demand_revision();

    // What anybody asks of it does.
    peer.show(DAEMON, &[Track::Page(1)]);
    without_a_clock(|| (call.demand_revision() != before).then_some(()))
        .await
        .expect("the desktop hears what anybody asks of it");
    assert!(
        moves.has_changed().unwrap(),
        "a demand moved and woke nothing that says demands"
    );
}
