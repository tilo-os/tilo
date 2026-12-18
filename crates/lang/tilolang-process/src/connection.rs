//! An instance's connection to its workspace: the broker connection the session opened for the
//! app's launch, and the device's store reached over it.
//!
//! Every resource the app keeps is in the workspace's one store, which the broker answers for:
//! the instance sends each read and write as a resource command on its connection and waits for
//! the answer ([`CallPort`]), as the runtime asks for each read before it goes on. Everything
//! else the connection delivers meanwhile (an invocation, presence, the member list) is kept for
//! the host's next frame ([`Connection::poll`]), in the order it came.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::rc::Rc;
use std::time::{Duration, Instant};

use collab_types::store::wire::{Command, Reply};
use collaboration::{CollabEvent, CollabRequest, CollabSendError, CollaborationManager, RouteSpec};
use tilo_resource_store::Port;

use crate::wait::Wake;

/// The route an instance joins, as a host that opens a connection of its own names it.
pub use collaboration::RouteSpec as Route;

/// How long a resource command waits for the store's answer before the read or write fails.
const ANSWER_WAIT: Duration = Duration::from_secs(30);
/// Why every command of a port fails once an answer came that its connection never woke it for.
const UNWOKEN: &str = "the workspace's store answered, but the connection never woke the wait \
                       for it: the connection was joined outside the wake scope its host waits \
                       on, so every command would wait out its time before its answer is read";
/// Why a command fails when the store did not answer within [`ANSWER_WAIT`]: what the person's
/// save bar says.
const NO_ANSWER: &str = "the workspace's store did not answer, so this change was not saved";
/// How long a command that the connection cannot take yet waits before it is offered again, when
/// nothing arrives on the connection sooner.
const SEND_RETRY: Duration = Duration::from_millis(20);
/// How long a record read made by a view waits for its answer: a store that answers at once
/// answers within this, and one that takes seconds costs the view its waiting state, never its
/// frame. A read made outside a view waits [`ANSWER_WAIT`], as a root must exist before the
/// window that names it opens.
const VIEW_WAIT: Duration = Duration::from_millis(10);
/// How long a record read a tree drawn after the first waits for its answer: long enough for
/// every answer the store gives under load, short enough that a store that hangs does not hold
/// the window for [`ANSWER_WAIT`]. What it has not answered is one value the call draws as not
/// answered, and reads again on the next change; the applied store is where the value stands.
const RENDER_WAIT: Duration = Duration::from_secs(2);
/// How long an answer found after its wait ran out waits for the wake its delivery writes before
/// the connection is judged never to write it ([`UNWOKEN`]). A delivery queues its answer and then
/// writes the wake, so an answer that lands as a wait runs out is found by the next look with its
/// wake still on the way, by as long as the delivering thread is put aside between the two: a
/// connection that writes its wake costs nothing here, and one that never does costs this once.
/// The wake is asked for as the count of what the connection wrote, not as what a wait left in
/// it: a wait that ran out may have taken the very wake the answer was delivered with.
const LATE_WAKE: Duration = Duration::from_secs(2);

/// What a command the store has not answered by its patience draws or says.
#[derive(Clone, Copy)]
enum GiveUp {
    /// A view's first tree: its waiting state, and the read asks again once the answer comes.
    Waiting,
    /// A tree drawn after it: that the device did not answer, while the rest of the screen stands.
    NotAnswered,
    /// Work outside a render: the command failed.
    Failed,
}

/// How long a command waits for the store's answer, and what its absence draws: a view's first
/// tree a pass's patience and its waiting state, a tree drawn after it a render's patience and
/// that the device did not answer, and work outside a render the whole answer wait, failing.
fn patience(writes: bool, answer_wait: Duration) -> (Duration, GiveUp) {
    if writes {
        return (answer_wait, GiveUp::Failed);
    }
    if tilolang_runtime::store::in_view() {
        (VIEW_WAIT, GiveUp::Waiting)
    } else if tilolang_runtime::store::in_render() {
        (RENDER_WAIT, GiveUp::NotAnswered)
    } else {
        (answer_wait, GiveUp::Failed)
    }
}

/// The answers the store gave to commands a view gave up on, by command: the read that asks
/// again takes the answer at once, and the host tells its views the store answered, so what they
/// drew as waiting is drawn as what the store says.
#[derive(Default)]
pub struct StoreAnswers {
    inner: RefCell<Waiting>,
}

#[derive(Default)]
struct Waiting {
    /// The request each command a view gave up on was asked under, by the command's bytes.
    inflight: HashMap<Vec<u8>, u64>,
    /// What the store answered a command a view gave up on, by the command's bytes, until the
    /// read that asks again takes it.
    kept: HashMap<Vec<u8>, Result<Vec<u8>, String>>,
    /// Whether any answer a view gave up on came since the host last asked.
    answered: bool,
}

impl StoreAnswers {
    /// The store answered the request `request_id`: when a view gave up on it, keep the answer
    /// for the read that asks again, and tell the host it came. Whether it was one.
    fn answered(&self, request_id: u64, result: &Result<Vec<u8>, String>) -> bool {
        let mut held = self.inner.borrow_mut();
        let Some(command) = held
            .inflight
            .iter()
            .find_map(|(command, asked)| (*asked == request_id).then(|| command.clone()))
        else {
            return false;
        };
        held.inflight.remove(&command);
        held.kept.insert(command, result.clone());
        held.answered = true;
        true
    }

    /// The answer to `command` a view gave up on, taken: the read that asks again is answered
    /// with what the store said, without asking it again.
    fn take(&self, command: &[u8]) -> Option<Result<Vec<u8>, String>> {
        self.inner.borrow_mut().kept.remove(command)
    }

    /// Whether `command` is on its way: a view asked it and the store has not answered yet. The
    /// next read of it draws waiting at once rather than asking the store again.
    fn waiting(&self, command: &[u8]) -> bool {
        self.inner.borrow().inflight.contains_key(command)
    }

    /// A view gave up on `command`, asked under `request_id`: its answer is kept for the read
    /// that asks again, and the host is woken for it.
    fn gave_up(&self, command: Vec<u8>, request_id: u64) {
        self.inner.borrow_mut().inflight.insert(command, request_id);
    }

    /// A write went out: what was read before it may be what it changed, so no answer kept or on
    /// its way is read as the store's. A view waiting on one runs again, and asks afresh.
    fn written(&self) {
        let mut held = self.inner.borrow_mut();
        held.kept.clear();
        if !held.inflight.is_empty() {
            held.answered = true;
        }
        held.inflight.clear();
    }

    /// Whether the store answered a read a view gave up on since this was last asked: what makes
    /// the views that drew their waiting state for it run again.
    fn take_answered(&self) -> bool {
        std::mem::take(&mut self.inner.borrow_mut().answered)
    }
}

/// The instance's broker connection, shared by its frames and its store.
pub struct Connection {
    manager: Rc<RefCell<CollaborationManager>>,
    /// What arrived while a resource command waited, for the next frame.
    held: Rc<RefCell<VecDeque<CollabEvent>>>,
    /// The answers a view gave up on, kept for the read that asks again.
    answers: Rc<StoreAnswers>,
    /// The request id each command is asked under, shared by every port of this connection: two
    /// ports must never name one request, or an answer is read as another's.
    next: Rc<Cell<u64>>,
    route: RouteSpec,
    /// Whether there is no broker: an instance on this device alone.
    local: bool,
    /// The wake this connection's deliveries write for its ports, for a connection joined in a
    /// wake scope of its own ([`Self::join`]): the session hands a connection to a process it
    /// joined, outside the wake scope the host waits on, so the connection carries its own.
    /// `None` for a connection joined inside its host's scope, whose ports are given that host's
    /// wake.
    own_wake: Option<Rc<Wake>>,
    /// The scope [`Self::own_wake`] is bound in, kept open while the connection's deliveries
    /// write it.
    scope: Option<Rc<tilo_wake::WakeScope>>,
}

impl Connection {
    /// The connection `manager`, joined on its primary route. For a manager this process joins
    /// itself, inside its host's wake scope, whose wake its ports are given; one the session
    /// joined and handed over joins in a scope of its own ([`Self::join`]).
    ///
    /// # Errors
    /// When the connection joined no route.
    pub fn new(manager: CollaborationManager) -> Result<Self, String> {
        let route = manager
            .primary_route()
            .map(|joined| joined.route().clone())
            .ok_or_else(|| "the connection joined no route".to_owned())?;
        Ok(Self {
            manager: Rc::new(RefCell::new(manager)),
            held: Rc::default(),
            answers: Rc::default(),
            next: Rc::new(Cell::new(1)),
            route,
            local: false,
            own_wake: None,
            scope: None,
        })
    }

    /// The connection `join` makes, joined inside a wake scope of its own that every delivery
    /// writes: what a connection the session joined and handed to this process needs, since no
    /// wake scope the host waits on was entered where it joined. Its ports wait on that wake
    /// ([`Self::port`]), so an answer wakes the command that asked for it at once.
    ///
    /// # Errors
    /// The wake did not open, `join` failed, or the connection joined no route.
    pub fn join(
        join: impl FnOnce() -> Result<CollaborationManager, String>,
    ) -> Result<Self, String> {
        // Whatever wake scope runs here (a phone's window, a capture) is woken as it was before:
        // this connection adds a wake of its own rather than taking that one's place.
        let beside = tilo_wake::WakeHandle::new();
        let mut scope = tilo_wake::WakeScope::new();
        let arrived = Rc::new(Wake::new().map_err(|error| error.to_string())?);
        let also = arrived.waker();
        scope
            .bind(move |_| {
                beside.notify_events();
                also();
            })
            .map_err(|error| error.to_string())?;
        let manager = {
            let _in_scope = scope.enter();
            join()?
        };
        let route = manager
            .primary_route()
            .map(|joined| joined.route().clone())
            .ok_or_else(|| "the connection joined no route".to_owned())?;
        Ok(Self {
            manager: Rc::new(RefCell::new(manager)),
            held: Rc::default(),
            answers: Rc::default(),
            next: Rc::new(Cell::new(1)),
            route,
            local: false,
            own_wake: Some(arrived),
            scope: Some(Rc::new(scope)),
        })
    }

    /// A connection to no broker: an instance whose workspace is on this device alone.
    #[must_use]
    pub fn local(route: RouteSpec) -> Self {
        Self {
            manager: Rc::new(RefCell::new(CollaborationManager::disabled())),
            held: Rc::default(),
            answers: Rc::default(),
            next: Rc::new(Cell::new(1)),
            route,
            local: true,
            own_wake: None,
            scope: None,
        }
    }

    /// Whether there is no broker.
    #[must_use]
    pub const fn is_local(&self) -> bool {
        self.local
    }

    /// The route the connection joined.
    #[must_use]
    pub fn route(&self) -> &RouteSpec {
        &self.route
    }

    /// The connection's manager, to send on.
    pub fn manager(&self) -> std::cell::RefMut<'_, CollaborationManager> {
        self.manager.borrow_mut()
    }

    /// The shared manager, for a holder that sends later than this frame's borrow: the runtime's
    /// invoker building a child call.
    #[must_use]
    pub fn shared_manager(&self) -> Rc<RefCell<CollaborationManager>> {
        Rc::clone(&self.manager)
    }

    /// What the connection delivered since the last poll: first what arrived while a resource
    /// command waited, then what is ready now. An answer to a read a view gave up on is kept for
    /// the read that asks again rather than handed on as an event no frame knows.
    pub fn poll(&self) -> Vec<CollabEvent> {
        let mut events: Vec<CollabEvent> = self.held.borrow_mut().drain(..).collect();
        events.extend(self.manager.borrow_mut().poll());
        events.retain(|event| {
            if let CollabEvent::ResourceCommandResult { request_id, result } = event
                && self.answers.answered(*request_id, result)
            {
                return false;
            }
            // The window's process takes each record's changes into its store as it is handed
            // them, which is what its route's readiness waited for.
            if let CollabEvent::Document { route, .. } = event {
                self.manager.borrow().record_applied(route);
            }
            true
        });
        events
    }

    /// Whether the store answered a read a view gave up on since this was last asked: the views
    /// that drew their waiting state for it run again, and read what it answered.
    #[must_use]
    pub fn store_answered(&self) -> bool {
        self.answers.take_answered()
    }

    /// The port the store sends its commands on. `arrived` is written whenever the connection
    /// has something new; without it, the connection's own wake ([`Self::join`]) is waited on,
    /// and for a connection joined inside its host's scope, the port looks again every
    /// millisecond.
    #[must_use]
    pub fn port(&self, arrived: Option<Rc<Wake>>) -> CallPort {
        CallPort {
            manager: Rc::clone(&self.manager),
            held: Rc::clone(&self.held),
            answers: Rc::clone(&self.answers),
            arrived: arrived.or_else(|| self.own_wake.clone()),
            _scope: self.scope.clone(),
            next: Rc::clone(&self.next),
            unwoken: Cell::new(false),
            answer_wait: ANSWER_WAIT,
        }
    }
}

/// The store's commands, sent on the instance's connection; see the module docs.
pub struct CallPort {
    manager: Rc<RefCell<CollaborationManager>>,
    /// A signed-out import keeps just the port. Its manager still needs the binding
    /// that wakes this port when the workspace answers.
    _scope: Option<Rc<tilo_wake::WakeScope>>,
    held: Rc<RefCell<VecDeque<CollabEvent>>>,
    /// The answers a view gave up on, kept for the read that asks again.
    answers: Rc<StoreAnswers>,
    /// Written whenever the connection has something new: what the port waits on for its
    /// answer. The host's own loop is woken beside it, so taking it here takes nothing from it.
    arrived: Option<Rc<Wake>>,
    /// The request id the next command is asked under, shared by every port of the connection.
    next: Rc<Cell<u64>>,
    /// An answer came that the connection never woke `arrived` for: the connection writes
    /// another wake, or none, so every answer would be found only once its wait ran out. Every
    /// command fails at once from then on, saying so.
    unwoken: Cell<bool>,
    /// How long a command waits for the store's answer, and for the connection to take it:
    /// [`ANSWER_WAIT`], shorter only for a test's port.
    answer_wait: Duration,
}

impl CallPort {
    /// Wait until the connection may have delivered something, or `until`: whether the wake
    /// ended the wait (always, without one: the port looks again every millisecond).
    fn wait(&self, until: Instant) -> bool {
        let Some(arrived) = &self.arrived else {
            std::thread::park_timeout(Duration::from_millis(1));
            return true;
        };
        let woken = arrived.wait_for(until.saturating_duration_since(Instant::now()));
        let _ = arrived.consume();
        woken
    }

    /// An answer was found after a wait that ran out: whether the connection wrote a wake since
    /// the command went out, waiting [`LATE_WAKE`] for one. A wake is a level the waits take out,
    /// so a wait that ran out as the answer's wake landed left nothing behind to find; the
    /// count of what the connection wrote is what says the port was woken. Only a connection that
    /// never writes its wake fails its port's commands.
    fn woken_late(&self, writes_before: Option<u64>) -> bool {
        let (Some(arrived), Some(writes_before)) = (&self.arrived, writes_before) else {
            return true;
        };
        let until = Instant::now()
            .checked_add(LATE_WAKE)
            .unwrap_or_else(Instant::now);
        loop {
            if arrived.writes() > writes_before {
                let _ = arrived.consume();
                return true;
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let _ = arrived.wait_for(left);
            let _ = arrived.consume();
        }
    }

    /// Keep what a poll of the connection delivered besides the answer this command waits for: an
    /// answer a view gave up on is kept for the read that asks again, and everything else waits
    /// for the host's next frame.
    fn keep(&self, events: impl IntoIterator<Item = CollabEvent>) {
        for event in events {
            if let CollabEvent::ResourceCommandResult { request_id, result } = &event
                && self.answers.answered(*request_id, result)
            {
                continue;
            }
            self.held.borrow_mut().push_back(event);
        }
    }

    /// What a command the store has not answered by its patience answers, as `give_up` says: a
    /// view's first tree draws its waiting state and reads again once the answer comes, a tree
    /// drawn after it draws that the device did not answer while the rest of the screen stands,
    /// and work outside a render fails.
    fn unanswered(
        &self,
        command: Vec<u8>,
        request_id: u64,
        kind: &str,
        give_up: GiveUp,
    ) -> Result<Reply, String> {
        match give_up {
            GiveUp::Waiting => {
                self.answers.gave_up(command, request_id);
                Ok(Reply::Pending)
            }
            GiveUp::NotAnswered => Err(tilolang_runtime::store::UNANSWERED.to_owned()),
            GiveUp::Failed => {
                tracing::warn!(request_id, kind, "a store command was not answered in time");
                Err(NO_ANSWER.to_owned())
            }
        }
    }

    /// Whether this port waits on a wake rather than looking again every millisecond.
    #[cfg(test)]
    pub fn waits_on_a_wake(&self) -> bool {
        self.arrived.is_some()
    }

    /// The same port, waiting `wait` for its answers: a test's store answers in milliseconds,
    /// so waiting a whole [`ANSWER_WAIT`] for one that does not costs it nothing it needs.
    #[cfg(test)]
    #[must_use]
    pub fn with_answer_wait(mut self, wait: Duration) -> Self {
        self.answer_wait = wait;
        self
    }
}

/// The name a store command of the encoded `command` is timed under: its kind.
fn asked(command: &[u8]) -> &'static str {
    let tag = command
        .strip_prefix(b"{\"")
        .or_else(|| command.strip_prefix(b"\""))
        .unwrap_or_default();
    let tag = tag
        .iter()
        .position(|byte| *byte == b'"')
        .and_then(|end| tag.get(..end))
        .unwrap_or_default();
    match tag {
        b"Get" => "store.ask.get",
        b"Query" => "store.ask.query",
        b"Count" => "store.ask.count",
        b"Content" | b"Contents" => "store.ask.content",
        b"Fields" | b"Values" => "store.ask.fields",
        b"Batch" | b"Put" | b"Edit" | b"Remove" => "store.ask.write",
        b"Positions" | b"PageAt" => "store.ask.positions",
        b"Records" | b"RecordChanges" | b"RecordChange" => "store.ask.records",
        b"Turn" => "store.ask.turn",
        b"Reach" => "store.ask.reach",
        _ => "store.ask.other",
    }
}

impl Port for CallPort {
    fn observe_rich(&self) -> bool {
        true
    }

    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.unwoken.get() {
            return Err(UNWOKEN.to_owned());
        }
        let request_id = self.next.get();
        self.next.set(request_id.wrapping_add(1));
        let writes = command.writes();
        let command = serde_json::to_vec(&command).map_err(|error| error.to_string())?;
        // A view that reads what the store has already answered reads it here, and one that reads
        // what is on its way draws waiting at once rather than asking again: the store is asked
        // once for each read a view waits for.
        if writes {
            // What was read before this write may be what it changes: no answer kept or on its
            // way is read as the store's any more.
            self.answers.written();
        } else {
            if let Some(answer) = self.answers.take(&command) {
                return serde_json::from_slice(&answer?).map_err(|error| error.to_string());
            }
            if self.answers.waiting(&command) {
                return Ok(Reply::Pending);
            }
        }
        // A view's read never waits on the store: one that has not answered by a pass's patience
        // is on its way, and the view draws its waiting state for it. A tree drawn after the
        // first waits a render's patience and then draws what the device did not answer while
        // the rest of the screen stands, so one hung answer costs it a value, never the frame.
        // A read or write outside a render waits for its answer, as a root must exist before
        // the window that names it opens.
        let (patience, give_up) = patience(writes, self.answer_wait);
        // Each kind of ask is timed on its own, from its send to its answer: what an open's
        // first turn waits on the store for, by what it asked.
        let kind = asked(&command);
        let _asked = tilo_resource::profiling::Phase::start(kind);
        let request = CollabRequest::ResourceCommand {
            request_id,
            command: command.clone(),
        };
        // What the connection had written before this command went out: its answer is woken by
        // a wake written after, and the wait that finds it may have taken that wake out already.
        let writes_before = self.arrived.as_ref().map(|arrived| arrived.writes());
        // A connection still joining its route to the store, or with earlier changes still
        // going out, takes the command once it can: the command waits for that as it waits for
        // its answer, the connection read meanwhile so the join goes on. Handing it over is the
        // connection's own work, not the store's, so a view's read waits as long for it as any.
        let handover = Instant::now()
            .checked_add(self.answer_wait)
            .unwrap_or_else(Instant::now);
        loop {
            let sent = self.manager.borrow_mut().try_send(request.clone());
            match sent {
                Ok(()) => break,
                Err(CollabSendError::Unavailable | CollabSendError::Busy)
                    if Instant::now() < handover =>
                {
                    let events = self.manager.borrow_mut().poll();
                    self.keep(events);
                    self.wait(
                        Instant::now()
                            .checked_add(SEND_RETRY)
                            .map_or(handover, |next| next.min(handover)),
                    );
                }
                Err(error) => {
                    return Err(format!("the workspace's store cannot be reached: {error}"));
                }
            }
        }
        let until = Instant::now()
            .checked_add(patience)
            .unwrap_or_else(Instant::now);
        let mut woken = true;
        loop {
            let mut answer = None;
            for event in self.manager.borrow_mut().poll() {
                match event {
                    CollabEvent::ResourceCommandResult {
                        request_id: answered,
                        result,
                    } if answered == request_id => answer = Some(result),
                    // An answer a view gave up on earlier: kept for the read that asks again.
                    CollabEvent::ResourceCommandResult { request_id, result }
                        if self.answers.answered(request_id, &result) => {}
                    other => self.held.borrow_mut().push_back(other),
                }
            }
            if let Some(answer) = answer {
                // A wait that ran out as the answer landed finds it before its wake: the wake
                // still comes, and only one that never does says the connection writes none.
                if !woken && !self.woken_late(writes_before) {
                    self.unwoken.set(true);
                    tracing::warn!(
                        request_id,
                        kind,
                        "a store command's answer came without its wake"
                    );
                    return Err(UNWOKEN.to_owned());
                }
                return serde_json::from_slice(&answer?).map_err(|error| error.to_string());
            }
            if Instant::now() >= until {
                return self.unanswered(command, request_id, kind, give_up);
            }
            woken = self.wait(until);
        }
    }
}

#[cfg(test)]
mod cost_tests {
    //! What one store command costs an instance: the command it sends on its connection, the
    //! broker transport that carries it, and the answer its frame is woken for. An action names
    //! many resources in the store, so it pays this per ask.

    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::arithmetic_side_effects,
        reason = "a test's unwrap and division are its assertions"
    )]

    use super::*;
    use collaboration::PeerTransport;

    /// A workspace whose store answers the connection's resource commands only once the test
    /// says it is answering: while it is not, a command is taken and never answered, as a store
    /// that hangs on one does.
    struct DeafStore {
        device: Option<Rc<tilo_resource_store::LocalPort>>,
        route: RouteSpec,
        answering: Rc<Cell<bool>>,
        asked: bool,
        inbox: Rc<RefCell<VecDeque<CollabEvent>>>,
    }

    impl PeerTransport for DeafStore {
        fn is_connected(&self) -> bool {
            true
        }

        fn send(&mut self, request: CollabRequest) -> Result<(), String> {
            match request {
                CollabRequest::Hello { .. } => self.asked = true,
                CollabRequest::ResourceCommand {
                    request_id,
                    command,
                } if self.answering.get() => {
                    let result = serde_json::from_slice::<Command>(&command)
                        .map_err(|error| error.to_string())
                        .and_then(|command| match &self.device {
                            Some(port) => port.command(command),
                            None => Ok(Reply::Count(0)),
                        })
                        .and_then(|reply| {
                            serde_json::to_vec(&reply).map_err(|error| error.to_string())
                        });
                    self.inbox
                        .borrow_mut()
                        .push_back(CollabEvent::ResourceCommandResult { request_id, result });
                }
                _ => {}
            }
            Ok(())
        }

        fn poll(&mut self) -> Vec<CollabEvent> {
            self.inbox.borrow_mut().drain(..).collect()
        }

        fn take_primary_route_result(&mut self) -> Option<Result<RouteSpec, String>> {
            self.asked.then(|| {
                self.asked = false;
                Ok(self.route.clone())
            })
        }
    }

    /// How many commands the trip is measured over.
    const ASKS: u32 = 100;

    /// The median, 95th percentile and longest of `samples`, by nearest rank.
    fn percentiles(mut samples: Vec<Duration>) -> (Duration, Duration, Duration) {
        samples.sort_unstable();
        let at = |percent: usize| {
            samples
                .get(samples.len().saturating_sub(1).saturating_mul(percent) / 100)
                .copied()
                .unwrap_or_default()
        };
        (at(50), at(95), samples.last().copied().unwrap_or_default())
    }

    #[test]
    fn a_session_joined_connections_answer_wakes_its_port() {
        let app = "so.tilo.handed";
        let workspace = uuid::Uuid::new_v4();
        let (fd, _captures, _broker) = collaboration::test_support::stand_up_fake_broker(
            collaboration::test_support::FakeBroker::default(),
        );
        // The session joined this connection and handed it over: no wake scope the host waits
        // on was entered where it joined, so the connection carries a wake of its own.
        let connection =
            Connection::join(|| Ok(collaboration::test_support::manager_on(fd, app, workspace)))
                .expect("the handed connection joined its route");
        let port = connection.port(None);
        // As in joined_port, the caller keeps the port alone for the transfer.
        drop(connection);
        assert!(
            port.waits_on_a_wake(),
            "the handed connection's port looks again every millisecond instead of waiting on \
             the wake its delivery writes"
        );
        let command = collab_types::store::wire::Command::RecordChanges {
            record: None,
            after: Vec::new(),
            from: 0,
        };
        let began = Instant::now();
        port.command(command)
            .expect("the store answers the handed connection's first command");
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "the answer was found after {:?}: the connection's delivery did not wake the port \
             that waited for it",
            began.elapsed()
        );
    }

    #[test]
    fn an_answer_found_before_its_wake_is_read_and_the_port_answers_on() {
        let app = "so.tilo.late";
        let workspace = uuid::Uuid::new_v4();
        let (fd, _captures, _broker) = collaboration::test_support::stand_up_fake_broker(
            collaboration::test_support::FakeBroker::default(),
        );
        // A delivery queues its answer, then writes the wake: here the wake comes well after a
        // view's patience, as it does when the delivering thread is put aside between the two on
        // a loaded machine.
        let late = VIEW_WAIT * 10;
        let mut scope = tilo_wake::WakeScope::new();
        let arrived = Rc::new(Wake::new().unwrap());
        let also = arrived.waker();
        scope
            .bind(move |_| {
                let also = std::sync::Arc::clone(&also);
                std::thread::spawn(move || {
                    std::thread::sleep(late);
                    also();
                });
            })
            .unwrap();
        let manager = {
            let _in_scope = scope.enter();
            collaboration::test_support::manager_on(fd, app, workspace)
        };
        let connection = Connection::new(manager).unwrap();
        let port = connection.port(Some(Rc::clone(&arrived)));
        let command = collab_types::store::wire::Command::RecordChanges {
            record: None,
            after: Vec::new(),
            from: 0,
        };
        port.command(command.clone())
            .expect("the store answers the first command");
        // Every wake written for what the join delivered has come and is taken.
        std::thread::sleep(late * 2);
        arrived.consume().unwrap();
        drop(connection.poll());
        // A view's read: its wait runs out with the answer already queued and its wake on the
        // way, and the next look finds the answer.
        let read = {
            let _view = tilolang_runtime::store::building_view();
            port.command(command.clone())
        };
        read.expect("a view's read whose wake came late is answered, not failed");
        let began = Instant::now();
        port.command(command)
            .expect("the port answers every command after a late wake");
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "the command after a late wake took {:?}",
            began.elapsed()
        );
    }

    /// A store whose answer is delivered with the wake the connection writes for it, and found
    /// only after a wait of the port's ran out: the wake is a level, so the wait that ran out took
    /// it out of the wake, and the look that finds the answer finds nothing left in it.
    struct WokenEarlierStore {
        route: RouteSpec,
        /// The port's wake, as the connection's delivery of the answer writes it.
        wake: tilolang_tilo::background::Waker,
        /// Whether the hello was taken and its route not yet answered.
        hello: bool,
        /// The request the command went out under, once it did.
        asked: Option<u64>,
        /// How many times the owner looked for events since the command went out.
        looks: u32,
    }

    impl PeerTransport for WokenEarlierStore {
        fn is_connected(&self) -> bool {
            true
        }

        fn send(&mut self, request: CollabRequest) -> Result<(), String> {
            match request {
                CollabRequest::Hello { .. } => self.hello = true,
                CollabRequest::ResourceCommand { request_id, .. } => self.asked = Some(request_id),
                _ => {}
            }
            Ok(())
        }

        fn poll(&mut self) -> Vec<CollabEvent> {
            let Some(request_id) = self.asked else {
                return Vec::new();
            };
            let look = self.looks;
            self.looks = look.saturating_add(1);
            match look {
                // The delivery wrote the answer's wake. The wait that follows takes it out of the
                // wake, and this look does not find the answer yet.
                0 => {
                    (self.wake)();
                    Vec::new()
                }
                // A wait has run out since: the answer is found with nothing left in the wake.
                2 => {
                    let result =
                        serde_json::to_vec(&Reply::Count(0)).map_err(|error| error.to_string());
                    vec![CollabEvent::ResourceCommandResult { request_id, result }]
                }
                _ => Vec::new(),
            }
        }

        fn take_primary_route_result(&mut self) -> Option<Result<RouteSpec, String>> {
            self.hello.then(|| {
                self.hello = false;
                Ok(self.route.clone())
            })
        }
    }

    #[test]
    fn an_answer_found_after_a_wait_took_its_wake_is_read() {
        let route = RouteSpec::app("so.tilo.woken", uuid::Uuid::new_v4());
        let arrived = Rc::new(Wake::new().expect("the port's wake opened"));
        let mut manager = CollaborationManager::with_peer_transport(WokenEarlierStore {
            route: route.clone(),
            wake: arrived.waker(),
            hello: false,
            asked: None,
            looks: 0,
        });
        assert!(
            manager.send(CollabRequest::Hello {
                app_id: route.app_id.clone(),
                cluster_id: route.cluster_id,
                record: None,
                resource_type: None,
                handle: None,
            }),
            "the workspace took the connection's hello"
        );
        manager.poll();
        let connection = Connection::new(manager)
            .expect("the connection joined the route its workspace acknowledged");
        let port = connection
            .port(Some(Rc::clone(&arrived)))
            .with_answer_wait(Duration::from_millis(200));
        let reply = port
            .command(Command::Count {
                kind: "so.tilo.tasks".to_owned(),
                filters: Vec::new(),
            })
            .expect(
                "the answer is read: the wake its delivery wrote was taken by a wait before it",
            );
        assert!(
            matches!(reply, Reply::Count(0)),
            "the store answered {reply:?}"
        );
    }

    fn note_connection(device: Rc<tilo_resource_store::LocalPort>) -> Connection {
        let route = RouteSpec::app("so.tilo.notes", uuid::Uuid::new_v4());
        let mut manager = CollaborationManager::with_peer_transport(DeafStore {
            route: route.clone(),
            answering: Rc::new(Cell::new(true)),
            asked: false,
            inbox: Rc::default(),
            device: Some(device),
        });
        assert!(manager.send(CollabRequest::Hello {
            app_id: route.app_id.clone(),
            cluster_id: route.cluster_id,
            record: None,
            resource_type: None,
            handle: None,
        }));
        manager.poll();
        Connection::new(manager).unwrap()
    }

    #[test]
    fn native_rich_call_port_keeps_a_peer_paragraph_after_a_stale_edit() {
        use collab_types::store::{Resource, wire::Edit};
        use serde_json::json;
        use tilo_resource_store::{LocalPort, Stamp};
        let device = Rc::new(LocalPort::in_memory());
        device.declare(tilo_resource_store::Schema {
            types: vec![tilo_resource_store::Type {
                name: "Note".into(),
                fields: Vec::new(),
                nested: Vec::new(),
                live: None,
                founding: Vec::new(),
                origin: None,
                version: 1,
            }],
            ..tilo_resource_store::Schema::default()
        });
        let connection = note_connection(device.clone());
        let port = connection.port(None);
        assert!(port.observe_rich());
        let stamp = |inv: &str| Stamp {
            invoker: "ada".into(),
            invocation: inv.into(),
            verb: "edit".into(),
            membership: vec!["member".into()],
            ..Stamp::default()
        };
        device
            .command(Command::Put {
                kind: "Note".into(),
                id: "n".into(),
                resource: Resource {
                    readers: "*".into(),
                    parent: None,
                    order: None,
                    fields: std::collections::BTreeMap::default(),
                    read: None,
                },
                stamp: stamp("create"),
            })
            .unwrap();
        let change = |inv: &str, heads, blocks: serde_json::Value| Command::Edit {
            kind: "Note".into(),
            id: "n".into(),
            stamp: stamp(inv),
            edits: vec![Edit::ObservedRich {
                gesture: true,
                heads,
                field: "body".into(),
                value: json!({"blocks":blocks}),
            }],
        };
        let block = |text: &str| json!({"kind":"paragraph","text":text});
        let observe = || {
            port.command(Command::ObserveRich {
                kind: "Note".into(),
                id: "n".into(),
            })
            .unwrap()
        };
        device
            .command(change("start", vec![], json!([block("Lake")])))
            .unwrap();
        let Reply::ObservedRich { heads, .. } = observe() else {
            panic!("missing heads")
        };
        device
            .command(change(
                "other",
                heads.clone(),
                json!([block("Lake"), block("Pier")]),
            ))
            .unwrap();
        assert!(matches!(
            port.command(change("mine", heads.clone(), json!([block("Lake!")]))),
            Ok(Reply::Written)
        ));
        assert!(port.command(change("stale", heads, json!([]))).is_err());
        let Reply::ObservedRich {
            content: Some(body),
            ..
        } = observe()
        else {
            panic!("missing note")
        };
        assert_eq!(
            body.get("body"),
            Some(&json!({"blocks":[block("Lake!"),block("Pier")]}))
        );
    }

    #[test]
    fn a_command_the_store_never_answers_fails_alone_and_the_next_is_answered() {
        let route = RouteSpec::app("so.tilo.deaf", uuid::Uuid::new_v4());
        let answering = Rc::new(Cell::new(false));
        let mut manager = CollaborationManager::with_peer_transport(DeafStore {
            device: None,
            route: route.clone(),
            answering: Rc::clone(&answering),
            asked: false,
            inbox: Rc::default(),
        });
        assert!(
            manager.send(CollabRequest::Hello {
                app_id: route.app_id.clone(),
                cluster_id: route.cluster_id,
                record: None,
                resource_type: None,
                handle: None,
            }),
            "the workspace took the connection's hello"
        );
        manager.poll();
        let connection = Connection::new(manager)
            .expect("the connection joined the route its workspace acknowledged");
        let port = connection
            .port(None)
            .with_answer_wait(Duration::from_millis(200));
        let command = Command::Count {
            kind: "so.tilo.tasks".to_owned(),
            filters: Vec::new(),
        };
        // The store takes this command and never answers it: it fails with what the person's
        // save bar says, once its own wait has run out.
        let error = port
            .command(command.clone())
            .expect_err("a command the store never answers fails");
        assert_eq!(error, NO_ANSWER);
        // The store answers again: the next command is sent and answered, rather than refused
        // because the one before it went unanswered.
        answering.set(true);
        let reply = port
            .command(command)
            .expect("the command after an unanswered one is sent and answered");
        assert!(
            matches!(reply, Reply::Count(0)),
            "the store answered {reply:?}"
        );
    }

    #[test]
    fn a_store_command_on_the_call_port_is_a_local_trip() {
        let app = "so.tilo.cost";
        let workspace = uuid::Uuid::new_v4();
        let (fd, _captures, _broker) = collaboration::test_support::stand_up_fake_broker(
            collaboration::test_support::FakeBroker::default(),
        );
        // The host's wake as [`crate::TilolangProcess::new`] binds it: the port waits on it for
        // its answer, and the connection writes it whenever it has something new.
        let mut scope = tilo_wake::WakeScope::new();
        let arrived = Rc::new(Wake::new().unwrap());
        let also = arrived.waker();
        scope.bind(move |_| also()).unwrap();
        let manager = {
            let _in_scope = scope.enter();
            collaboration::test_support::manager_on(fd, app, workspace)
        };
        let connection = Connection::new(manager).unwrap();
        let port = connection.port(Some(Rc::clone(&arrived)));
        let command = collab_types::store::wire::Command::RecordChanges {
            record: None,
            after: Vec::new(),
            from: 0,
        };
        // The first command joins the route; the trip is measured over the ones after it, which
        // is what an action's loop makes.
        let joining = Instant::now();
        port.command(command.clone())
            .expect("the store answers the first command");
        let first = joining.elapsed();
        let mut samples = Vec::new();
        for ask in 0..ASKS {
            let started = Instant::now();
            port.command(command.clone())
                .unwrap_or_else(|error| panic!("ask {ask} was not answered: {error}"));
            samples.push(started.elapsed());
        }
        let (median, p95, longest) = percentiles(samples);
        eprintln!(
            "a store command on the call port: first {first:?}, then median {median:?}, \
             p95 {p95:?}, max {longest:?} over {ASKS} commands"
        );
        assert!(
            p95 < Duration::from_millis(2),
            "one store command on the call port has a p95 of {p95:?} (median {median:?}, max \
             {longest:?}): the store is on this device, so its answer is a wake, not a wait for \
             something to happen"
        );
    }
}
