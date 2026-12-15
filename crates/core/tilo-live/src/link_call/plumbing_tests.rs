//! Whether an origin's broadcast reaches a client over a link at all: the plumbing the
//! daemon's hand-back rides.

use std::future::Future;
use std::sync::Arc;
use std::task::Poll;
use std::time::Duration;

use moq_net::Timestamp;

use crate::carrier::{Accepted, OriginTask, accept, origin_config, start};
use crate::link::{End, Session};

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_origins_broadcast_reaches_the_client_over_the_link() {
    let (daemon, client) = tokio::net::UnixStream::pair().unwrap();
    let (out, _out_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let (into, _into_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let broadcast = out.create_broadcast("held").unwrap();
    let track = broadcast
        .create_track("heard", moq_net::track::Info::default())
        .unwrap();
    let mut group = track.append_group().unwrap();
    group
        .write_frame(Timestamp::ZERO, b"hello".as_slice())
        .unwrap();
    group.finish().unwrap();
    broadcast
        .announce(moq_net::origin::Route::default())
        .unwrap();
    let server = moq_net::Server::new().with_publisher(out.consume());
    let (reader, writer) = daemon.into_split();
    let transport = Session::new(reader, writer, End::Listener);
    tokio::spawn({
        let server = server;
        async move {
            let Ok((accepted, ())) =
                accept(transport, move |_| async move { Some((server, ())) }, || {}).await
            else {
                return;
            };
            let Accepted {
                session,
                driver,
                pace,
                ..
            } = accepted;
            let mut driver = std::pin::pin!(pace.drive(driver));
            tokio::select! {
                _ = session.closed() => {}
                _ = &mut driver => {}
            }
        }
    });
    let (reader, writer) = client.into_split();
    let transport = Session::new(reader, writer, End::Dialler);
    let _connected = start(transport, &[0], None, Some(into.clone()))
        .await
        .unwrap();
    let consumer = into.consume();
    let got = tokio::time::timeout(Duration::from_secs(5), consumer.routed_broadcast("held"))
        .await
        .expect("the client hears of the broadcast")
        .expect("the broadcast is announced");
    let track = got.track("heard").unwrap();
    let mut subscriber = tokio::time::timeout(
        Duration::from_secs(5),
        track.subscribe(moq_net::track::Subscription::default()),
    )
    .await
    .expect("the client subscribes")
    .unwrap();
    let mut group = tokio::time::timeout(
        Duration::from_secs(5),
        moq_net::kio::wait(|waiter| subscriber.poll_recv_group(waiter)),
    )
    .await
    .expect("a group reaches the client")
    .unwrap()
    .unwrap();
    let frame = group.read_frame().await.unwrap().unwrap();
    assert_eq!(frame.payload.as_ref(), b"hello");
}

/// The shape the daemon and its desktop use: each end publishes one broadcast and reads the
/// other's, over one link.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn both_ends_publish_and_read_over_one_link() {
    let (daemon, client) = tokio::net::UnixStream::pair().unwrap();
    let (server_in, _a) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let (server_out, _b) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let (client_out, _c) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let (client_in, _d) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let held = server_out.create_broadcast("held").unwrap();
    let heard = held
        .create_track("heard", moq_net::track::Info::default())
        .unwrap();
    held.announce(moq_net::origin::Route::default()).unwrap();
    let capture = client_out.create_broadcast("capture").unwrap();
    let _audio = capture
        .create_track("audio", moq_net::track::Info::default())
        .unwrap();
    capture.announce(moq_net::origin::Route::default()).unwrap();
    let server = moq_net::Server::new()
        .with_subscriber(server_in.clone())
        .with_publisher(server_out.clone());
    let (mut reader, writer) = daemon.into_split();
    tokio::spawn(async move {
        let Ok(_toward) = crate::link::read_route(&mut reader).await else {
            return;
        };
        let transport = Session::new(reader, writer, End::Listener);
        let Ok((accepted, ())) =
            accept(transport, move |_| async move { Some((server, ())) }, || {}).await
        else {
            return;
        };
        let Accepted {
            session,
            driver,
            pace,
            ..
        } = accepted;
        let mut driver = std::pin::pin!(pace.drive(driver));
        tokio::select! {
            _ = session.closed() => {}
            _ = &mut driver => {}
        }
    });
    let (reader, mut writer) = client.into_split();
    crate::link::write_route(&mut writer, &crate::link::Toward::Here)
        .await
        .unwrap();
    let transport = Session::new(reader, writer, End::Dialler);
    let _connected = start(
        transport,
        &[0],
        Some(client_out.consume()),
        Some(client_in.clone()),
    )
    .await
    .unwrap();
    // The client reads the daemon's broadcast.
    let broadcast = tokio::time::timeout(
        Duration::from_secs(5),
        client_in.consume().routed_broadcast("held"),
    )
    .await
    .expect("the client hears of held")
    .expect("held is announced");
    let mut subscriber = tokio::time::timeout(
        Duration::from_secs(5),
        broadcast
            .track("heard")
            .unwrap()
            .subscribe(moq_net::track::Subscription::default()),
    )
    .await
    .expect("the client subscribes")
    .unwrap();
    let mut group = heard.append_group().unwrap();
    group
        .write_frame(Timestamp::ZERO, b"hello".as_slice())
        .unwrap();
    group.finish().unwrap();
    let mut group = tokio::time::timeout(
        Duration::from_secs(5),
        moq_net::kio::wait(|waiter| subscriber.poll_recv_group(waiter)),
    )
    .await
    .expect("a group reaches the client")
    .unwrap()
    .unwrap();
    assert_eq!(
        group.read_frame().await.unwrap().unwrap().payload.as_ref(),
        b"hello"
    );
    // The daemon reads the client's broadcast.
    let broadcast = tokio::time::timeout(
        Duration::from_secs(5),
        server_in.consume().routed_broadcast("capture"),
    )
    .await
    .expect("the daemon hears of capture")
    .expect("capture is announced");
    assert!(broadcast.track("audio").is_ok());
}

/// A task that serves a link, held so a test can poll it where it waits.
type Serving = std::pin::Pin<Box<dyn Future<Output = ()> + Send>>;

/// Where a test keeps the serving task while the session moves under it.
type Pinned = Arc<std::sync::Mutex<Option<Serving>>>;

/// A waker that counts how often it is woken: what a task registered with whatever it waits on.
struct Counting(Arc<std::sync::atomic::AtomicU64>);

impl Counting {
    fn new() -> (Arc<Self>, std::task::Waker) {
        let counting = Arc::new(Self(Arc::new(std::sync::atomic::AtomicU64::new(0))));
        let waker = std::task::Waker::from(Arc::clone(&counting));
        (counting, waker)
    }

    fn count(&self) -> u64 {
        self.0.load(std::sync::atomic::Ordering::Relaxed)
    }
}

impl std::task::Wake for Counting {
    fn wake(self: Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    }
}

/// What serves a link says demands waits on demands moving, and the session's other moves leave
/// it sleeping: the task itself is driven here, so a return to the whole-move watch wakes it and
/// fails, even though it would send nothing more.
#[tokio::test(flavor = "current_thread")]
async fn say_demands_waits_on_demands_and_no_other_move() {
    use crate::live::Track;
    use crate::live_session::{Heard, session_for_test};
    use crate::roster::Roster;

    let (_relay, live) = session_for_test(Roster::new(std::iter::empty()));
    let (held, _held_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let broadcast = held.create_broadcast("held").unwrap();
    let track = broadcast
        .create_track(super::DEMAND, moq_net::track::Info::default())
        .unwrap();
    let (counting, waker) = Counting::new();
    let mut context = std::task::Context::from_waker(&waker);
    let mut serving = Box::pin(super::say_demands(Arc::clone(&live), track));
    assert!(
        serving.as_mut().poll(&mut context).is_pending(),
        "the demand task returned while the session runs"
    );
    let woken = counting.count();

    // An object heard is one of the session's moves, and must not wake what says demands.
    live.hear_for_test(Heard {
        sender: [2; 32],
        track: Track::Presence,
        sequence: 0,
        body: Vec::new(),
    });
    assert_eq!(
        counting.count(),
        woken,
        "an object heard woke what says demands"
    );

    // A demand moving does.
    live.demand_moved_for_test();
    assert!(
        counting.count() > woken,
        "a demand moved and woke nothing that says demands"
    );
}

/// The end hands the "left" objects over before its last move, and what serves a link that stops
/// at the last move takes them. The tap runs inside `deliver` before the object is queued, so at
/// that moment the session is ended and the queue is still empty: a task that stopped on the
/// ended flag would be ready there and leave the object behind.
#[tokio::test(flavor = "current_thread")]
async fn hand_heard_hands_over_what_the_end_left_it() {
    use std::task::Context;

    use crate::live::Track;
    use crate::live_session::session_for_test;
    use crate::roster::Roster;

    const PEER: [u8; 32] = [2; 32];
    let (_relay, live) = session_for_test(Roster::new(std::iter::empty()));
    let (held, _held_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let broadcast = held.create_broadcast("held").unwrap();
    let track = broadcast
        .create_track(super::HEARD, moq_net::track::Info::default())
        .unwrap();

    let (counting, waker) = Counting::new();
    let mut context = Context::from_waker(&waker);
    let handing: Serving = Box::pin(super::hand_heard(Arc::clone(&live), track));
    let slot = Arc::new(std::sync::Mutex::new(Some(handing)));
    let ready_at_the_tap = Arc::new(std::sync::Mutex::new(None));
    assert!(
        poll_serve(&slot, &mut context).is_pending(),
        "what serves the link returned before the session moved"
    );
    {
        let slot = Arc::clone(&slot);
        let ready = Arc::clone(&ready_at_the_tap);
        let waker = waker.clone();
        let tapping = Arc::clone(&live);
        live.tap(
            Track::Presence,
            Arc::new(move |_heard| {
                // The left object is not queued yet, and the session is ended: a move made now is
                // what wakes a task into looking before the end's objects land.
                assert!(tapping.ended(), "the tap ran before the session ended");
                tapping.moved_for_test();
                let mut context = Context::from_waker(&waker);
                let outcome = poll_serve(&slot, &mut context);
                *ready.lock().unwrap() = Some(outcome.is_ready());
                true
            }),
        );
    }
    live.read_for_test(PEER);
    live.end_for_test();
    assert_eq!(
        *ready_at_the_tap.lock().unwrap(),
        Some(false),
        "what serves the link stopped when the session ended, before the objects it left were queued"
    );
    assert!(
        counting.count() > 0,
        "the end woke nothing that serves the link"
    );

    // The last move woke it: it drains what the end queued and stops.
    assert!(
        poll_serve(&slot, &mut context).is_ready(),
        "what serves the link still waits after the session's last move"
    );
    assert!(
        live.try_recv().is_none(),
        "the task stopped before it handed over what the end left it"
    );
}

/// Poll the task in `slot` once, with the waker `context` carries.
fn poll_serve(slot: &Pinned, context: &mut std::task::Context<'_>) -> Poll<()> {
    slot.lock()
        .unwrap()
        .as_mut()
        .expect("the task is in the slot")
        .as_mut()
        .poll(context)
}

/// A move after the end does not hide it: a reader that waited for a hold past what the session
/// reads at once is woken by the end, and its leaving the wait is one more move. What serves the
/// link still stops, so it does not stay open for the life of the link.
#[tokio::test(flavor = "current_thread")]
async fn a_move_after_the_end_does_not_keep_what_serves_the_link_waiting() {
    use crate::live_session::{MAX_HEARD, session_for_test};
    use crate::roster::Roster;

    let (_relay, live) = session_for_test(Roster::new(std::iter::empty()));
    let (held, _held_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let broadcast = held.create_broadcast("held").unwrap();
    let track = broadcast
        .create_track(super::HEARD, moq_net::track::Info::default())
        .unwrap();
    let handing = tokio::spawn(super::hand_heard(Arc::clone(&live), track));
    settle_tasks().await;

    // As many devices read as the session reads at once, and one more waiting for a hold.
    let (counting, waker) = Counting::new();
    for device in 0..u8::try_from(MAX_HEARD).expect("a small bound") {
        assert!(
            live.hold_for_test([device.saturating_add(1); 32], &waker),
            "device {device} takes a hold"
        );
    }
    let beyond = [0xEE; 32];
    assert!(
        !live.hold_for_test(beyond, &waker),
        "a device past the bound waits for a hold"
    );
    assert_eq!(counting.count(), 0);

    live.end_for_test();
    assert!(
        counting.count() > 0,
        "the end woke not the reader waiting for a hold"
    );
    // The woken reader finds the session ended and leaves its wait: a move after the last one.
    live.stop_waiting_for_test(beyond);
    settle_tasks().await;
    assert!(
        handing.is_finished(),
        "a move after the end kept what serves the link waiting"
    );
}

/// Over a minute of the paused clock nothing wakes the tasks waiting for heard
/// objects, demand changes or the next key.
#[tokio::test(start_paused = true, flavor = "current_thread")]
async fn an_idle_link_wakes_nothing_on_a_timer() {
    use crate::live_session::session_for_test;
    use crate::roster::Roster;

    let (_relay, live) = session_for_test(Roster::new(std::iter::empty()));
    let (held, _held_task) = OriginTask::produce(origin_config(1 << 20, Duration::from_secs(5)));
    let broadcast = held.create_broadcast("held").unwrap();
    let heard = broadcast
        .create_track(super::HEARD, moq_net::track::Info::default())
        .unwrap();
    let demand = broadcast
        .create_track(super::DEMAND, moq_net::track::Info::default())
        .unwrap();
    let input = broadcast.create_track(super::INPUT, None).unwrap();
    let mut reader = super::Reader::new(
        input
            .subscribe(moq_net::track::Subscription::default().with_max_age(super::CAPTURE_RETAIN)),
        true,
    );
    let (counting, waker) = Counting::new();
    let mut context = std::task::Context::from_waker(&waker);
    let mut handing = Box::pin(super::hand_heard(Arc::clone(&live), heard));
    let mut saying = Box::pin(super::say_demands(Arc::clone(&live), demand));
    let mut reading = Box::pin(reader.next());
    assert!(handing.as_mut().poll(&mut context).is_pending());
    assert!(saying.as_mut().poll(&mut context).is_pending());
    assert!(reading.as_mut().poll(&mut context).is_pending());
    let woken = counting.count();
    for _ in 0..60 {
        tokio::time::advance(Duration::from_secs(1)).await;
        settle_tasks().await;
    }
    assert_eq!(
        counting.count(),
        woken,
        "an idle task woke on a timer of its own"
    );
}

/// Let every task the runtime holds run to its next wait.
async fn settle_tasks() {
    for _ in 0..200 {
        tokio::task::yield_now().await;
    }
}
