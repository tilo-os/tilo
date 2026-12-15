use std::collections::HashMap;
use std::io::{Read as _, Write as _};
use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex, OnceLock};

use serde_json::{Value, json};
use tilo_actions::api::ActionAddress;
use tilo_actions::outcome::{ActionOutput, InvocationId};
use tilo_actions::remote::{
    ActionCallError, ActionProvider, Caller, CataloguePage, CatalogueQuery, Completer,
    InvocationReceipt, InvocationState, InvokeRequest, Pending, ReceiptStatus, RemoteActionTarget,
    TestProvider, pending,
};
use tilo_lock::MutexRecover as _;

use super::{Again, Link, LinkStatus, Relink};

fn block_on<T>(future: impl Future<Output = T>) -> T {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap()
        .block_on(future)
}

fn target(provider: &str, action: &str) -> RemoteActionTarget {
    RemoteActionTarget {
        provider: provider.into(),
        address: ActionAddress::new(provider, action),
    }
}

fn ask(provider: &str, action: &str, input: Value) -> InvokeRequest {
    let Value::Object(input) = input else {
        panic!("an input is an object")
    };
    InvokeRequest::plain(target(provider, action), input)
}

/// An end serving `provider` to whoever is on the other end, as `caller`.
fn end<H: ActionProvider + Clone + Send + Sync + 'static>(
    stream: UnixStream,
    provider: H,
    caller: Caller,
) -> Link {
    Link::open(
        stream,
        Box::new(move |_| Ok((provider.clone(), caller.clone()))),
        tilo_action_calls::serve,
    )
    .unwrap()
}

/// The answer each end gives: what it is, and what it was asked.
fn named(name: &'static str) -> Arc<TestProvider> {
    Arc::new(TestProvider::new().completing(move |request| ActionOutput {
        value: Some(json!({ "end": name, "asked": request.target.address.action })),
        resources: Vec::new(),
    }))
}

#[test]
fn both_ends_call_each_other_over_one_connection() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let daemon_provider = named("daemon");
    let session_provider = named("session");
    let daemon = end(
        daemon,
        Arc::clone(&daemon_provider),
        Caller::local_person("ada"),
    );
    let session = end(
        session,
        Arc::clone(&session_provider),
        Caller::local_system(),
    );

    let answered = block_on(session.call(None, ask("shell", "launch", json!({}))));
    assert_eq!(
        answered.unwrap().value,
        Some(json!({ "end": "daemon", "asked": "launch" }))
    );
    let answered = block_on(daemon.call(None, ask("session.windows", "move", json!({}))));
    assert_eq!(
        answered.unwrap().value,
        Some(json!({ "end": "session", "asked": "move" }))
    );
    assert_eq!(
        daemon_provider.callers(),
        [Caller::local_person("ada")],
        "a call is asked as the caller the answering end decides, never one the asker names"
    );
}

#[test]
fn a_refused_call_is_refused_through_the_connection() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let provider = named("daemon");
    let _daemon = Link::open(
        daemon,
        Box::new(move |frame| match frame.workspace.as_deref() {
            Some("someone-elses") => Err(ActionCallError::Refused {
                reason: "this workspace is not the person's".into(),
            }),
            _ => Ok((Arc::clone(&provider), Caller::local_person("ada"))),
        }),
        tilo_action_calls::serve,
    )
    .unwrap();
    let session = end(session, named("session"), Caller::local_system());
    let refused = block_on(session.call(
        Some("someone-elses".into()),
        ask("shell", "launch", json!({})),
    ));
    assert_eq!(
        refused,
        Err(ActionCallError::Refused {
            reason: "this workspace is not the person's".into()
        })
    );
}

/// A provider that takes a descriptor the other end handed, by the number a call names, and
/// answers what it reads from it.
#[derive(Clone)]
struct Reading(Arc<OnceLock<Link>>);

impl ActionProvider for Reading {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::default()))
    }

    fn invoke(
        &self,
        _: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let tilo_actions::remote::InvokeArgument::Json(input) = &request.argument else {
            panic!("a paste names its file")
        };
        let number = input
            .get("file")
            .and_then(Value::as_u64)
            .and_then(|number| u32::try_from(number).ok());
        let link = self.0.get().unwrap();
        let status = match number.and_then(|number| link.take(number)) {
            Some(fd) => {
                let mut read = String::new();
                std::fs::File::from(fd).read_to_string(&mut read).unwrap();
                ReceiptStatus::Completed {
                    output: ActionOutput {
                        value: Some(Value::String(read)),
                        resources: Vec::new(),
                    },
                }
            }
            None => ReceiptStatus::Rejected {
                error: ActionCallError::InvalidRequest {
                    reason: "no such descriptor was handed".into(),
                },
            },
        };
        Pending::ready(Ok(InvocationReceipt {
            invocation: request.invocation,
            status,
        }))
    }

    fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _: &Caller, _: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        Pending::ready(Ok(()))
    }
}

#[test]
fn a_descriptor_is_handed_with_the_call_that_names_it() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let held = Arc::new(OnceLock::new());
    let daemon = end(
        daemon,
        Reading(Arc::clone(&held)),
        Caller::local_person("ada"),
    );
    held.set(daemon).ok().unwrap();
    let session = end(session, named("session"), Caller::local_system());

    let mut answers = Vec::new();
    for copied in ["the first file", "the second file"] {
        let (read, mut write) = UnixStream::pair().unwrap();
        write.write_all(copied.as_bytes()).unwrap();
        drop(write);
        let number = session.hand(std::os::fd::OwnedFd::from(read)).unwrap();
        answers.push(
            block_on(session.call(None, ask("shell", "paste", json!({ "file": number }))))
                .unwrap()
                .value,
        );
    }
    assert_eq!(
        answers,
        [
            Some(json!("the first file")),
            Some(json!("the second file"))
        ]
    );
    let taken_twice = block_on(session.call(None, ask("shell", "paste", json!({ "file": 0 }))));
    assert!(
        matches!(taken_twice, Err(ActionCallError::InvalidRequest { .. })),
        "a descriptor is taken once: {taken_twice:?}"
    );
}

/// Where a parked call's receipt goes, by its id.
type Running = HashMap<InvocationId, Completer<Result<InvocationReceipt, ActionCallError>>>;

/// A provider whose calls run until they are cancelled, keeping which were.
#[derive(Clone, Default)]
struct Parked {
    running: Arc<Mutex<Running>>,
    cancelled: Arc<Mutex<Vec<InvocationId>>>,
    asked: Arc<Mutex<Vec<InvocationId>>>,
}

impl ActionProvider for Parked {
    fn query(
        &self,
        _: &Caller,
        _: CatalogueQuery,
    ) -> Pending<Result<CataloguePage, ActionCallError>> {
        Pending::ready(Ok(CataloguePage::default()))
    }

    fn invoke(
        &self,
        _: &Caller,
        request: InvokeRequest,
    ) -> Pending<Result<InvocationReceipt, ActionCallError>> {
        let (answer, answered) = pending();
        self.asked.lock_recover().push(request.invocation);
        self.running
            .lock_recover()
            .insert(request.invocation, answer);
        answered
    }

    fn observe(&self, _: &Caller, _: &InvocationId) -> Option<InvocationState> {
        None
    }

    fn cancel(&self, _: &Caller, id: &InvocationId) -> Pending<Result<(), ActionCallError>> {
        self.cancelled.lock_recover().push(*id);
        let running = self.running.lock_recover().remove(id);
        if let Some(running) = running {
            running.complete(Ok(InvocationReceipt {
                invocation: *id,
                status: ReceiptStatus::Cancelled { message: None },
            }));
        }
        Pending::ready(Ok(()))
    }
}

/// Wait, on the test's clock, until `done` says so.
fn until(what: &str, done: impl Fn() -> bool) {
    let started = std::time::Instant::now();
    while !done() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "{what} did not happen"
        );
        std::thread::yield_now();
    }
}

#[test]
fn dropping_an_ask_cancels_it_on_the_other_end() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let parked = Parked::default();
    let _daemon = end(daemon, parked.clone(), Caller::local_person("ada"));
    let session = end(session, named("session"), Caller::local_system());
    let request = ask("shell", "orders", json!({}));
    let invocation = request.invocation;
    block_on(async {
        let call = session.call(None, request);
        // Asked, then given up on before any answer came.
        let gave_up = tokio::time::timeout(std::time::Duration::from_millis(50), call).await;
        assert!(gave_up.is_err(), "nothing answered the parked call");
    });
    until("the cancel", || {
        parked.cancelled.lock_recover().contains(&invocation)
    });
}

#[test]
fn a_link_that_ends_cancels_what_the_other_end_still_runs_for_it() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let parked = Parked::default();
    let _daemon = end(daemon, parked.clone(), Caller::local_person("ada"));
    let session = end(session, named("session"), Caller::local_system());
    let call = std::thread::spawn({
        let session = session.clone();
        move || block_on(session.call(None, ask("shell", "orders", json!({}))))
    });
    until("the ask", || !parked.asked.lock_recover().is_empty());
    session.end();
    let answered = call.join().unwrap();
    assert!(
        matches!(answered, Err(ActionCallError::Unavailable { .. })),
        "the asker hears the link dropped: {answered:?}"
    );
    let asked = parked.asked.lock_recover().clone();
    until("the cancel", || *parked.cancelled.lock_recover() == asked);
}

/// A daemon that can be restarted: each dial makes a new end serving `serving`, unless it is
/// down.
struct Restartable<H> {
    serving: H,
    up: Arc<Mutex<bool>>,
    ends: Arc<Mutex<Vec<Link>>>,
}

impl<H: ActionProvider + Clone + Send + Sync + 'static> Restartable<H> {
    fn dial(&self) -> Result<UnixStream, String> {
        if !*self.up.lock_recover() {
            return Err("the daemon is not running".into());
        }
        let (daemon, session) = UnixStream::pair().map_err(|error| error.to_string())?;
        self.ends.lock_recover().push(end(
            daemon,
            self.serving.clone(),
            Caller::local_person("ada"),
        ));
        Ok(session)
    }

    fn crash(&self) {
        *self.up.lock_recover() = false;
        for daemon in self.ends.lock_recover().drain(..) {
            daemon.end();
        }
    }
}

#[test]
fn a_call_in_flight_when_the_daemon_restarts_is_refused_or_asked_once_more() {
    let parked = Parked::default();
    let daemon = Arc::new(Restartable {
        serving: parked.clone(),
        up: Arc::new(Mutex::new(true)),
        ends: Arc::default(),
    });
    let open = |stream| {
        Link::open(
            stream,
            Box::new(|_| Ok((named("session"), Caller::local_system()))),
            tilo_action_calls::serve,
        )
    };
    let first = open(daemon.dial().unwrap()).unwrap();
    let dialing = Arc::clone(&daemon);
    let relink = Relink::keep(first, Box::new(move || dialing.dial()), Box::new(open)).unwrap();
    let statuses = Arc::new(Mutex::new(Vec::new()));
    relink.on_status(Arc::new({
        let statuses = Arc::clone(&statuses);
        move |status: &LinkStatus| statuses.lock_recover().push(status.clone())
    }));
    let relinked = Arc::new(Mutex::new(0));
    relink.on_link(Arc::new({
        let relinked = Arc::clone(&relinked);
        move |_: &Link| *relinked.lock_recover() += 1
    }));

    let write = std::thread::spawn({
        let relink = relink.clone();
        move || block_on(relink.call(None, ask("shell", "write", json!({})), Again::Never))
    });
    let read = std::thread::spawn({
        let relink = relink.clone();
        move || block_on(relink.call(None, ask("shell", "readable", json!({})), Again::Once))
    });
    until("both asks", || parked.asked.lock_recover().len() == 2);
    daemon.crash();
    let write = write.join().unwrap();
    assert!(
        matches!(write, Err(ActionCallError::Unavailable { .. })),
        "a write in flight is refused where its caller sees it: {write:?}"
    );
    until("the wait for a link", || {
        statuses
            .lock_recover()
            .iter()
            .any(|status| matches!(status, LinkStatus::Unreachable { .. }))
    });
    assert!(matches!(
        relink.status(),
        LinkStatus::Reconnecting | LinkStatus::Unreachable { .. }
    ));
    *daemon.up.lock_recover() = true;
    until("the read asked again", || {
        parked.asked.lock_recover().len() == 3
    });
    let asked_again = parked.asked.lock_recover()[2];
    let running = parked.running.lock_recover().remove(&asked_again).unwrap();
    running.complete(Ok(InvocationReceipt {
        invocation: asked_again,
        status: ReceiptStatus::Completed {
            output: ActionOutput {
                value: Some(json!(true)),
                resources: Vec::new(),
            },
        },
    }));
    assert_eq!(read.join().unwrap().unwrap().value, Some(json!(true)));
    assert_eq!(relink.status(), LinkStatus::Linked);
    assert_eq!(relink.generation(), 1);
    assert_eq!(
        *relinked.lock_recover(),
        2,
        "told of the first link and the new one"
    );
    relink.stop();
}

/// Once the reader has seen the socket close, a desktop must not hand a
/// new write to that link. Stopping the keeper leaves no other thread to
/// update its cached status on behalf of the reader.
#[test]
fn a_closed_socket_cannot_still_offer_the_desktop_a_link() {
    let (_daemon, socket) = UnixStream::pair().unwrap();
    let first = end(socket, named("session"), Caller::local_system());
    let closed = first.closed();
    let relink = Relink::keep(
        first,
        Box::new(|| panic!("a stopped link must not dial")),
        Box::new(|_| panic!("no replacement")),
    )
    .unwrap();
    assert_eq!(relink.status(), LinkStatus::Linked);
    relink.stop();
    assert!(closed.wait().is_some());
    assert!(matches!(relink.link(), Err(LinkStatus::Reconnecting)));
    assert_eq!(relink.status(), LinkStatus::Reconnecting);
    let answer = block_on(relink.call(None, ask("shell", "write", json!({})), Again::Never));
    assert!(matches!(answer, Err(ActionCallError::Unavailable { .. })));
}

/// A close callback runs on the reader. It can wait for a request on the
/// same connection without holding up the very event that completes it.
#[test]
fn a_close_callback_can_collect_the_interrupted_call() {
    let (daemon, socket) = UnixStream::pair().unwrap();
    let parked = Parked::default();
    let daemon = end(daemon, parked.clone(), Caller::local_person("ada"));
    let session = end(socket, named("session"), Caller::local_system());
    let request = session
        .client()
        .invoke(&Caller::local_system(), ask("shell", "write", json!({})));
    until("the daemon taking the write", || {
        !parked.asked.lock_recover().is_empty()
    });
    let (done, observed) = pending();
    session.closed().then(move |_| {
        done.complete(matches!(
            request.wait_timeout(std::time::Duration::from_secs(5)),
            Ok(Some(Err(ActionCallError::Unavailable { .. })))
        ));
    });
    daemon.end();
    assert_eq!(observed.wait(), Some(true));
    assert_eq!(parked.asked.lock_recover().len(), 1);
}

/// A link that is done for good refuses what would wait for the next one.
#[test]
fn a_call_waiting_for_a_link_that_does_not_come_is_refused() {
    let (_daemon, session) = UnixStream::pair().unwrap();
    let first = end(session, named("session"), Caller::local_system());
    first.end();
    let relink = Relink::keep(
        first,
        Box::new(|| Err("the daemon is not running".into())),
        Box::new(|_| Err(std::io::Error::other("never"))),
    )
    .unwrap();
    until("the link noticed it ended", || relink.link().is_err());
    relink.stop();
    let refused = block_on(relink.call(None, ask("shell", "readable", json!({})), Again::Once));
    assert!(matches!(refused, Err(ActionCallError::Unavailable { .. })));
}

/// A call the other end takes long to answer holds up none after it: a provider there that asks
/// back in turn, or waits on its own loop, never stalls the link's other calls.
#[test]
fn a_slow_call_holds_up_no_call_after_it() {
    let (daemon, session) = UnixStream::pair().unwrap();
    let parked = Parked::default();
    let quick = named("session");
    let _session = Link::open(
        session,
        Box::new({
            let parked = parked.clone();
            move |frame| match &frame.message {
                tilo_actions::remote::RemoteActionMessage::Invoke(request)
                    if request.target.address.action == "slow" =>
                {
                    Ok((
                        Arc::new(parked.clone()) as Arc<dyn ActionProvider + Send + Sync>,
                        Caller::local_system(),
                    ))
                }
                _ => Ok((
                    Arc::clone(&quick) as Arc<dyn ActionProvider + Send + Sync>,
                    Caller::local_system(),
                )),
            }
        }),
        tilo_action_calls::serve,
    )
    .unwrap();
    let daemon = end(daemon, named("daemon"), Caller::local_person("ada"));
    let slow = daemon.call(None, ask("settings", "slow", json!({})));
    let waiting = std::thread::spawn(move || block_on(slow));
    until("the slow call reaches the session", || {
        !parked.asked.lock_recover().is_empty()
    });
    let answered = block_on(daemon.call(None, ask("settings", "quick", json!({}))));
    assert_eq!(
        answered.unwrap().value,
        Some(json!({ "end": "session", "asked": "quick" })),
        "the call after a slow one is answered while the slow one runs"
    );
    daemon.end();
    assert!(
        waiting.join().unwrap().is_err(),
        "the slow call is refused once the link ends"
    );
    until("the session cancels the slow call it still ran", || {
        !parked.cancelled.lock_recover().is_empty()
    });
}

/// A call or an answer too large for a frame fails that call alone, with why, in either
/// direction: the link carries the calls after it as before.
#[test]
fn a_frame_too_large_fails_its_call_and_keeps_the_link() {
    let large = "x".repeat(tilo_actions::remote::MAX_REMOTE_ACTION_FRAME_BYTES + 1);
    let (daemon, session) = UnixStream::pair().unwrap();
    let answered_large = large.clone();
    let session_provider = Arc::new(TestProvider::new().completing(move |request| ActionOutput {
        value: Some(if request.target.address.action == "large" {
            json!(answered_large)
        } else {
            json!({ "end": "session", "asked": request.target.address.action })
        }),
        resources: Vec::new(),
    }));
    let daemon = end(daemon, named("daemon"), Caller::local_person("ada"));
    let session = end(session, session_provider, Caller::local_system());

    let asked = block_on(session.call(None, ask("shell", "launch", json!({ "with": large }))));
    let Err(ActionCallError::Unavailable { reason }) = asked else {
        panic!("a call too large for a frame is refused: {asked:?}");
    };
    assert!(reason.contains("was not sent"), "{reason}");
    let answered = block_on(daemon.call(None, ask("session.windows", "large", json!({}))));
    let Err(ActionCallError::Unavailable { reason }) = answered else {
        panic!("an answer too large for a frame refuses its call: {answered:?}");
    };
    assert!(reason.contains("larger than a frame"), "{reason}");

    assert_eq!(
        block_on(daemon.call(None, ask("session.windows", "move", json!({}))))
            .unwrap()
            .value,
        Some(json!({ "end": "session", "asked": "move" })),
        "the daemon's calls go on after both"
    );
    assert_eq!(
        block_on(session.call(None, ask("shell", "launch", json!({}))))
            .unwrap()
            .value,
        Some(json!({ "end": "daemon", "asked": "launch" })),
        "the session's calls go on after both"
    );
}
