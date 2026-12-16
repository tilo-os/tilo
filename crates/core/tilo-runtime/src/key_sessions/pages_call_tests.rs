//! A page's call, as its view reaches it: the steps of the instance the page shows go to the
//! browser that shows it, a view in no call reads who is in the calls from the workspace's
//! presence without opening anything in the browser, and what the browser answers says whether
//! the page carries a call, also after the page reconnects or its view's process ends.

use std::sync::Mutex;
use std::task::Poll;
use std::time::Duration;

use tilo_actions::remote::native_media::{
    BROWSER_UNANSWERED, Command, NO_CALL_MEDIA_LANE, PAGE_CARRIES_NO_CALL, Request, Roster,
    Snapshot, State, page_deadline,
};
use tilo_app_host::collab_app_broker::{
    CallMediaConnection, CallMediaFuture, CallMediaServices, CallReach, MediaRequestContext,
};

use super::*;
use crate::device::call_media::{CallMediaLane, answer_line};
use crate::device::page_media::PageMedia;

const WORKSPACE: &str = "0b6a8f2c-3d4e-4f5a-8b9c-0d1e2f3a4b5c";
/// The page, the instance whose view it shows, and the process that runs that instance.
const PAGE: u64 = 1;
const INSTANCE: u64 = 7;
const PID: u64 = 70;
const ADA: &str = "cdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcdcd";
const BO: &str = "efefefefefefefefefefefefefefefefefefefefefefefefefefefefefefefef";

/// This device's own call, which a window's view reaches: it answers every step with a live
/// call, and hears which processes went.
#[derive(Default)]
struct Seat {
    asked: Mutex<Vec<Command>>,
    gone: Mutex<Vec<u64>>,
}

impl CallMediaServices for Seat {
    fn command(&self, _: MediaRequestContext, request: Request) -> CallMediaFuture {
        self.asked.lock_recover().push(request.command);
        Box::pin(async { Ok(in_state(State::Live)) })
    }

    fn disconnect(&self, peer_id: u64) {
        self.gone.lock_recover().push(peer_id);
    }
}

/// The workspace's presence, as it says who is in each of its calls.
#[derive(Default)]
struct Board {
    calls: Mutex<Vec<Roster>>,
    moved: Arc<tokio::sync::Notify>,
}

impl Board {
    fn say(&self, calls: Vec<Roster>) {
        *self.calls.lock_recover() = calls;
        self.moved.notify_waiters();
    }
}

impl PagePresence for Board {
    fn present(&self, _workspace: &str) -> Vec<Present> {
        Vec::new()
    }

    fn moved(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.moved)
    }

    fn calls(&self, workspace: &str) -> Vec<Roster> {
        if WorkspaceId::parse(workspace) == WorkspaceId::parse(WORKSPACE) {
            self.calls.lock_recover().clone()
        } else {
            Vec::new()
        }
    }
}

/// A call in `state`, as a browser or the seat answers with it.
fn in_state(state: State) -> Snapshot {
    Snapshot {
        state,
        issue: None,
        ..Snapshot::unavailable()
    }
}

/// The standup's call: Ada with her microphone off, and Bo hearing nothing.
fn standup() -> Roster {
    Roster {
        channel_id: "standup".to_owned(),
        people: vec![ADA.to_owned(), BO.to_owned()],
        muted: vec![ADA.to_owned(), BO.to_owned()],
        deafened: vec![BO.to_owned()],
        ..Roster::default()
    }
}

/// A page that shows the view of [`INSTANCE`], the seat, the workspace's presence, and the lane
/// the view's commands take.
struct Shown {
    pages: Pages,
    seat: Arc<Seat>,
    board: Arc<Board>,
    lane: CallMediaConnection,
}

fn shown() -> Shown {
    let pages = Pages::default();
    let board = Arc::new(Board::default());
    pages.presence_through(Arc::clone(&board) as Arc<dyn PagePresence>);
    let shown = {
        let seat = Arc::new(Seat::default());
        let service: Arc<dyn CallMediaServices> = Arc::new(PageMedia {
            pages: pages.clone(),
            seat: Arc::clone(&seat) as Arc<dyn CallMediaServices>,
        });
        let context = MediaRequestContext::daemon_line(
            PID,
            "so.tilo.chat".to_owned(),
            WORKSPACE.to_owned(),
            Arc::new(|| Ok(())),
        );
        Shown {
            pages,
            seat,
            board,
            lane: CallMediaConnection::new(service, context),
        }
    };
    shown.open(PAGE, INSTANCE);
    shown
}

impl Shown {
    /// The device opens page `page` for the view of `instance`.
    fn open(&self, page: u64, instance: u64) {
        let caller = Caller::authenticated([1; 32], [2; 32]).in_workspace(WORKSPACE);
        let workspace = WorkspaceId::parse(WORKSPACE).expect("a workspace id");
        self.pages
            .0
            .route_call(page, workspace, "so.tilo.chat", &caller, Some(instance));
    }

    /// The view of [`INSTANCE`] asks its call `command`.
    fn ask(&self, command: Command) -> CallMediaFuture {
        self.ask_as(INSTANCE, command)
    }

    /// The view of `instance` asks its call `command`.
    fn ask_as(&self, instance: u64, command: Command) -> CallMediaFuture {
        self.lane.command_reaching(
            CallReach::Page(instance),
            Request {
                version: 1,
                intent: 1,
                command,
            },
        )
    }

    /// What the browser of `page` is handed since it was last handed anything.
    fn handed(&self, page: u64) -> Vec<(u64, Command)> {
        self.pages
            .0
            .take_calls(page)
            .into_iter()
            .map(|(id, request)| (id, request.command))
            .collect()
    }

    /// The browser of `page` answers its step `id` with a call in `state`.
    fn answers(&self, page: u64, id: u64, state: State) {
        self.pages
            .0
            .answer_call(page, id, CallAnswer::Answered(Box::new(in_state(state))));
    }

    /// The browser of `page` answers the question a page asks it once it opens, what it carries:
    /// a call in `state`, or none.
    fn probed(&self, page: u64, state: Option<State>) {
        let handed = self.handed(page);
        let [(id, Command::Status)] = handed[..] else {
            panic!("a page asks its browser what it carries first: {handed:?}");
        };
        match state {
            Some(state) => self.answers(page, id, state),
            None => self.pages.0.answer_call(
                page,
                id,
                CallAnswer::Refused(PAGE_CARRIES_NO_CALL.to_owned()),
            ),
        }
    }

    /// The view of [`INSTANCE`] joins the standup and its browser says it is in it.
    async fn joined(&self) {
        let join = self.ask(Command::Join {
            channel_id: "standup".to_owned(),
        });
        let [(id, Command::Join { .. })] = self.handed(PAGE)[..] else {
            panic!("the join reaches the browser");
        };
        self.answers(PAGE, id, State::Live);
        let live = join.await.expect("the browser joins");
        assert_eq!(live.state, State::Live);
    }

    /// Whether the page waits for no answer of its browser.
    fn waits_for_nothing(&self) -> bool {
        self.pages.0.calls.lock_recover().waiting.is_empty()
    }
}

/// Poll `future` once: whether it is still waiting.
async fn waits(future: &mut CallMediaFuture) -> bool {
    std::future::poll_fn(|context| Poll::Ready(future.as_mut().poll(context).is_pending())).await
}

/// Someone opens Chat on a page in the middle of a call: the view reads who is in it, with who
/// has their microphone off and who hears nothing, from the workspace's presence, and the
/// browser is asked nothing, so no live peer opens for a view that only looks. The watch is held
/// until presence moves, and then answered with what it says.
#[tokio::test]
async fn a_view_in_no_call_reads_the_calls_from_presence_and_its_browser_opens_nothing() {
    let page = shown();
    page.probed(PAGE, None);
    page.board.say(vec![standup()]);
    let first = page
        .ask(Command::Watch { revision: 0 })
        .await
        .expect("a view in no call reads the calls");
    assert_eq!(first.state, State::Idle, "the page is in no call");
    assert_eq!(first.rosters, vec![standup()], "the whole roster shows");
    let mut held = page.ask(Command::Watch {
        revision: first.revision,
    });
    assert!(waits(&mut held).await, "nothing moved: the watch is held");
    let mut later = standup();
    later.people.push(ME.to_owned());
    page.board.say(vec![later.clone()]);
    let moved = held.await.expect("the watch is answered as presence moves");
    assert_eq!(moved.rosters, vec![later]);
    assert_ne!(moved.revision, first.revision);
    let status = page
        .ask(Command::Status)
        .await
        .expect("a view in no call reads its status");
    assert_eq!(status.state, State::Idle);
    assert!(
        page.handed(PAGE).is_empty(),
        "the browser is asked nothing until the view joins"
    );
}

const ME: &str = "abababababababababababababababababababababababababababababababab";

/// A watch held while the page was in no call is the browser's once the view joins: it is
/// answered with what the browser says, so the view never reads "no call" after its join, and
/// the call it reaches is still known as the view's, so the view's process ending mutes it.
#[tokio::test]
async fn a_watch_held_in_no_call_is_the_browsers_once_the_view_joins() {
    let page = shown();
    page.probed(PAGE, None);
    let first = page
        .ask(Command::Watch { revision: 0 })
        .await
        .expect("a view in no call reads the calls");
    let mut held = page.ask(Command::Watch {
        revision: first.revision,
    });
    assert!(waits(&mut held).await, "nothing moved: the watch is held");
    let join = page.ask(Command::Join {
        channel_id: "standup".to_owned(),
    });
    assert!(
        waits(&mut held).await,
        "the held watch now waits for the browser"
    );
    let handed = page.handed(PAGE);
    let [
        (join_id, Command::Join { .. }),
        (watch_id, Command::Watch { revision: 0 }),
    ] = handed[..]
    else {
        panic!("the join, then the held watch, reach the browser: {handed:?}");
    };
    page.answers(PAGE, join_id, State::Joining);
    page.answers(PAGE, watch_id, State::Live);
    assert_eq!(
        held.await.expect("the browser answers the watch").state,
        State::Live
    );
    assert_eq!(join.await.expect("the join").state, State::Joining);
    page.lane.disconnect();
    assert_eq!(
        page.handed(PAGE)
            .into_iter()
            .map(|(_, command)| command)
            .collect::<Vec<_>>(),
        quieted(),
        "the browser quiets the call of the view that went"
    );
}

/// What a browser whose view went is asked: its microphone, camera and shared screen off.
fn quieted() -> Vec<Command> {
    vec![
        Command::SetMuted { muted: true },
        Command::SetCamera { on: false },
        Command::SetScreen { on: false },
    ]
}

/// A page carries a call from the view's join until its leave: the browser has every step
/// between, a join of the channel the view moved to included, and after the leave a step the
/// view asks is answered by the page with no call, never handed to a browser that is in none.
#[tokio::test]
async fn a_page_carries_a_call_from_its_join_until_its_leave() {
    let page = shown();
    page.probed(PAGE, None);
    let shown_before = page
        .ask(Command::Show { pictures: vec![] })
        .await
        .expect("a view in no call shows nothing, and is told so");
    assert_eq!(shown_before.state, State::Idle);
    assert_eq!(
        page.ask(Command::SetMuted { muted: true })
            .await
            .expect_err("a page in no call mutes nothing"),
        PAGE_CARRIES_NO_CALL
    );
    assert!(page.handed(PAGE).is_empty(), "nothing reached the browser");

    page.joined().await;
    let mute = page.ask(Command::SetMuted { muted: true });
    let [(id, Command::SetMuted { muted: true })] = page.handed(PAGE)[..] else {
        panic!("the mute reaches the browser");
    };
    page.answers(PAGE, id, State::Live);
    mute.await.expect("the browser mutes");

    // The view moved to another channel of the record: its join names that channel.
    let moved = page.ask(Command::Join {
        channel_id: "design".to_owned(),
    });
    let handed = page.handed(PAGE);
    let [(id, Command::Join { ref channel_id })] = handed[..] else {
        panic!("the join of the other channel reaches the browser: {handed:?}");
    };
    assert_eq!(channel_id, "design");
    page.answers(PAGE, id, State::Live);
    moved.await.expect("the browser moves to the other channel");

    let leave = page.ask(Command::Leave);
    let [(id, Command::Leave)] = page.handed(PAGE)[..] else {
        panic!("the leave reaches the browser");
    };
    page.answers(PAGE, id, State::Idle);
    leave.await.expect("the browser leaves");
    assert_eq!(
        page.ask(Command::SetCamera { on: true })
            .await
            .expect_err("a page that left carries no call"),
        PAGE_CARRIES_NO_CALL
    );
    assert!(page.handed(PAGE).is_empty(), "nothing reached the browser");
    assert!(page.waits_for_nothing());
}

/// A step and a watch the browser leaves unanswered are each given up at the page's own limit,
/// exactly: the lane holds a page's request no longer than the page does, and the view is told
/// the call is unknown, never that it ended.
#[tokio::test(start_paused = true)]
async fn a_page_request_the_browser_leaves_unanswered_is_given_up_at_its_limit() {
    let page = shown();
    page.probed(PAGE, None);
    page.joined().await;
    for command in [
        Command::SetMuted { muted: false },
        Command::Watch { revision: 0 },
    ] {
        let request = Request {
            version: 1,
            intent: 1,
            command,
        };
        let limit = page_deadline(&request);
        let started = tokio::time::Instant::now();
        let refused = tokio::time::timeout(
            limit.saturating_add(Duration::from_secs(1)),
            CallMediaLane::answer(page.lane.clone(), CallReach::Page(INSTANCE), request),
        )
        .await
        .expect("the page gives the request up within its limit")
        .expect_err("the browser never answers");
        assert_eq!(started.elapsed(), limit, "given up at the page's own limit");
        assert_eq!(refused, BROWSER_UNANSWERED);
        assert!(
            answer_line(1, Err(refused)).contains(BROWSER_UNANSWERED),
            "the view is told the call is unknown"
        );
        assert!(page.waits_for_nothing(), "the page stops waiting for it");
        page.handed(PAGE);
    }
}

/// A join the browser answers only after the device gave up on it still says the page carries
/// the call: steps the view asks meanwhile reach the browser, and so do they after it, until a
/// leave the browser answers leaves the page in no call.
#[tokio::test(start_paused = true)]
async fn a_join_the_browser_answers_late_still_carries_the_call() {
    let page = shown();
    page.probed(PAGE, None);
    let refused = page
        .ask(Command::Join {
            channel_id: "standup".to_owned(),
        })
        .await
        .expect_err("the browser does not answer in time");
    assert_eq!(refused, BROWSER_UNANSWERED);
    let [(join, Command::Join { .. })] = page.handed(PAGE)[..] else {
        panic!("the join reached the browser");
    };
    let mute = page.ask(Command::SetMuted { muted: true });
    let [(id, Command::SetMuted { .. })] = page.handed(PAGE)[..] else {
        panic!("a step after an unanswered join reaches the browser");
    };
    page.answers(PAGE, join, State::Live);
    page.answers(PAGE, id, State::Live);
    mute.await.expect("the browser mutes");
    let watch = page.ask(Command::Watch { revision: 0 });
    let [(id, Command::Watch { .. })] = page.handed(PAGE)[..] else {
        panic!("the page carries the call its late answer joined");
    };
    page.answers(PAGE, id, State::Live);
    assert_eq!(watch.await.expect("the watch").state, State::Live);
    let leave = page.ask(Command::Leave);
    let [(id, Command::Leave)] = page.handed(PAGE)[..] else {
        panic!("the leave reaches the browser");
    };
    page.answers(PAGE, id, State::Idle);
    leave.await.expect("the browser leaves");
    assert_eq!(
        page.ask(Command::SetMuted { muted: false })
            .await
            .expect_err("the page left the call its late answer joined"),
        PAGE_CARRIES_NO_CALL
    );
    assert!(page.handed(PAGE).is_empty(), "nothing reached the browser");
}

/// A view that moves its page's call to another channel, whose join the browser answers only
/// after the device gave up on it, saying it is in no call, leaves the page carrying none: the
/// call it moved from is not taken to go on, so a mute is answered here and never handed to a
/// browser that left it.
#[tokio::test(start_paused = true)]
async fn a_move_the_browser_answers_late_in_no_call_leaves_the_page_in_none() {
    let page = shown();
    page.probed(PAGE, None);
    page.joined().await;
    let refused = page
        .ask(Command::Join {
            channel_id: "design".to_owned(),
        })
        .await
        .expect_err("the browser does not answer in time");
    assert_eq!(refused, BROWSER_UNANSWERED);
    let [(moved, Command::Join { .. })] = page.handed(PAGE)[..] else {
        panic!("the move reached the browser");
    };
    page.answers(PAGE, moved, State::Ended);
    assert_eq!(
        page.ask(Command::SetMuted { muted: false })
            .await
            .expect_err("the page carries no call after its move ended in none"),
        PAGE_CARRIES_NO_CALL
    );
    assert!(page.handed(PAGE).is_empty(), "nothing reached the browser");
}

/// A leave pressed while the join still waits for the browser leaves the page in no call,
/// whatever the join's own answer says: the browser applies the leave after it.
#[tokio::test]
async fn a_leave_beside_an_unanswered_join_leaves_the_page_in_no_call() {
    let page = shown();
    page.probed(PAGE, None);
    let join = page.ask(Command::Join {
        channel_id: "standup".to_owned(),
    });
    let leave = page.ask(Command::Leave);
    let handed = page.handed(PAGE);
    let [(join_id, Command::Join { .. }), (leave_id, Command::Leave)] = handed[..] else {
        panic!("the join and the leave reach the browser: {handed:?}");
    };
    page.answers(PAGE, join_id, State::Live);
    page.answers(PAGE, leave_id, State::Idle);
    join.await.expect("the join");
    leave.await.expect("the leave");
    assert_eq!(
        page.ask(Command::SetMuted { muted: false })
            .await
            .expect_err("the page carries no call"),
        PAGE_CARRIES_NO_CALL
    );
}

/// A page that reconnects keeps its browser's call, which the view on the page opened again
/// reaches: the page asks its browser what it carries, and the new view's watch and steps go to
/// the browser from then on, so its person can mute or leave a call they are still in.
#[tokio::test]
async fn a_page_that_reconnects_lets_its_new_view_reach_the_call_its_browser_kept() {
    const AGAIN: u64 = 2;
    const NEW_INSTANCE: u64 = 8;
    let page = shown();
    page.probed(PAGE, None);
    page.joined().await;
    page.pages.0.forget_page(PAGE);
    page.open(AGAIN, NEW_INSTANCE);
    page.probed(AGAIN, Some(State::Live));
    let watch = page.ask_as(NEW_INSTANCE, Command::Watch { revision: 0 });
    let [(id, Command::Watch { .. })] = page.handed(AGAIN)[..] else {
        panic!("the new view's watch reaches the browser");
    };
    page.answers(AGAIN, id, State::Live);
    assert_eq!(watch.await.expect("the watch").state, State::Live);
    let mute = page.ask_as(NEW_INSTANCE, Command::SetMuted { muted: true });
    let [(id, Command::SetMuted { muted: true })] = page.handed(AGAIN)[..] else {
        panic!("the new view's mute reaches the browser");
    };
    page.answers(AGAIN, id, State::Live);
    mute.await.expect("the browser mutes");
    assert_eq!(
        page.ask(Command::SetMuted { muted: false })
            .await
            .expect_err("the old view has no page any more"),
        PAGE_CARRIES_NO_CALL
    );
}

/// A view whose process ends while its page carries a call leaves the browser's microphone,
/// camera and shared screen off, so nothing it captures goes out behind a view that is gone; a
/// page in no call is asked nothing.
#[tokio::test]
async fn a_view_whose_process_ends_leaves_its_call_muted() {
    let idle = shown();
    idle.probed(PAGE, None);
    idle.lane.disconnect();
    assert!(
        idle.handed(PAGE).is_empty(),
        "a page in no call is asked nothing"
    );

    let page = shown();
    page.probed(PAGE, None);
    page.joined().await;
    page.lane.disconnect();
    assert_eq!(
        page.handed(PAGE)
            .into_iter()
            .map(|(_, command)| command)
            .collect::<Vec<_>>(),
        quieted(),
        "the browser quiets the call"
    );
    assert_eq!(
        *page.seat.gone.lock_recover(),
        [PID],
        "the seat hears the process went"
    );
}

/// A leave pressed before the browser said what it carries reaches the browser, which may still be
/// in the call it kept across a reconnect; and a refusal that does not say the browser is in no
/// call leaves the page asking the browser.
#[tokio::test]
async fn a_leave_before_the_browser_says_what_it_carries_reaches_it() {
    let page = shown();
    let leave = page.ask(Command::Leave);
    let handed = page.handed(PAGE);
    let [(probe, Command::Status), (id, Command::Leave)] = handed[..] else {
        panic!("the question of what it carries, then the leave, reach the browser: {handed:?}");
    };
    page.answers(PAGE, probe, State::Live);
    page.pages
        .0
        .answer_call(PAGE, id, CallAnswer::Refused("the call is busy".to_owned()));
    assert_eq!(leave.await.expect_err("the leave"), "the call is busy");
    let mute = page.ask(Command::SetMuted { muted: true });
    let [(id, Command::SetMuted { muted: true })] = page.handed(PAGE)[..] else {
        panic!("the page still carries the call its browser has not left");
    };
    page.answers(PAGE, id, State::Live);
    mute.await.expect("the browser mutes");
}

/// A request is given up when the future that asked it is dropped before it is polled: the page
/// already waits for it, and stops.
#[tokio::test]
async fn a_dropped_call_future_gives_up_its_request() {
    let page = shown();
    page.probed(PAGE, None);
    drop(page.ask(Command::Join {
        channel_id: "standup".to_owned(),
    }));
    assert!(page.waits_for_nothing());
}

/// A window's view reaches this device's own call, a run that shows nothing reaches none, and an
/// instance no page shows reaches no page's browser.
#[tokio::test]
async fn a_window_reaches_the_seat_and_nothing_else_reaches_a_page() {
    let page = shown();
    page.probed(PAGE, None);
    let window = page
        .lane
        .command_reaching(CallReach::Window, Request::new(Command::Status))
        .await
        .expect("the seat answers a window");
    assert_eq!(window.state, State::Live);
    assert_eq!(*page.seat.asked.lock_recover(), [Command::Status]);
    assert_eq!(
        page.lane
            .command_reaching(CallReach::Nothing, Request::new(Command::Status))
            .await
            .expect_err("a run that shows nothing has no call"),
        NO_CALL_MEDIA_LANE
    );
    assert_eq!(
        page.ask_as(
            INSTANCE + 1,
            Command::Join {
                channel_id: "standup".to_owned(),
            },
        )
        .await
        .expect_err("no page shows that instance"),
        PAGE_CARRIES_NO_CALL
    );
    assert!(
        page.handed(PAGE).is_empty(),
        "the page's browser is asked nothing"
    );
}
