//! An instance's connection to its workspace: the broker connection the session opened for the
//! app's launch, and the device's store reached over it.
//!
//! Every resource the app keeps is in the workspace's one store, which the broker answers for:
//! the instance sends each read and write as a resource command on its connection and waits for
//! the answer ([`CallPort`]), as the runtime asks for each read before it goes on. Everything
//! else the connection delivers meanwhile (an invocation, presence, the member list) is kept for
//! the host's next frame ([`Connection::poll`]), in the order it came.

use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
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
/// save bar says, and what every command after it says at once.
const NO_ANSWER: &str = "the workspace's store did not answer, so this change was not saved";
/// How long a command that the connection cannot take yet waits before it is offered again, when
/// nothing arrives on the connection sooner.
const SEND_RETRY: Duration = Duration::from_millis(20);

/// The instance's broker connection, shared by its frames and its store.
pub struct Connection {
    manager: Rc<RefCell<CollaborationManager>>,
    /// What arrived while a resource command waited, for the next frame.
    held: Rc<RefCell<VecDeque<CollabEvent>>>,
    route: RouteSpec,
    /// Whether there is no broker: an instance on this device alone.
    local: bool,
}

impl Connection {
    /// The connection `manager`, joined on its primary route.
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
            route,
            local: false,
        })
    }

    /// A connection to no broker: an instance whose workspace is on this device alone.
    #[must_use]
    pub fn local(route: RouteSpec) -> Self {
        Self {
            manager: Rc::new(RefCell::new(CollaborationManager::disabled())),
            held: Rc::default(),
            route,
            local: true,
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
    /// command waited, then what is ready now.
    pub fn poll(&self) -> Vec<CollabEvent> {
        let mut events: Vec<CollabEvent> = self.held.borrow_mut().drain(..).collect();
        events.extend(self.manager.borrow_mut().poll());
        // The window's process takes each record's changes into its store as it is handed them,
        // which is what its route's readiness waited for.
        for event in &events {
            if let CollabEvent::Document { route, .. } = event {
                self.manager.borrow().record_applied(route);
            }
        }
        events
    }

    /// The port the store sends its commands on. `arrived` is written whenever the connection
    /// has something new; without it the port looks again every millisecond.
    #[must_use]
    pub fn port(&self, arrived: Option<Rc<Wake>>) -> CallPort {
        CallPort {
            manager: Rc::clone(&self.manager),
            held: Rc::clone(&self.held),
            arrived,
            next: Cell::new(1),
            unwoken: Cell::new(false),
            stalled: Cell::new(false),
        }
    }
}

/// The store's commands, sent on the instance's connection; see the module docs.
pub struct CallPort {
    manager: Rc<RefCell<CollaborationManager>>,
    held: Rc<RefCell<VecDeque<CollabEvent>>>,
    /// Written whenever the connection has something new: what the port waits on for its
    /// answer. The host's own loop is woken beside it, so taking it here takes nothing from it.
    arrived: Option<Rc<Wake>>,
    next: Cell<u64>,
    /// An answer came that the connection never woke `arrived` for: the connection writes
    /// another wake, or none, so every answer would be found only once its wait ran out. Every
    /// command fails at once from then on, saying so.
    unwoken: Cell<bool>,
    /// A command waited out [`ANSWER_WAIT`] and nothing has come back since: every command made
    /// meanwhile fails at once, so a press behind a stalled one is answered now instead of
    /// waiting out a bound of its own and queueing the person's next presses behind it. Anything
    /// the connection delivers says it is answering again.
    stalled: Cell<bool>,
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
    fn command(&self, command: Command) -> Result<Reply, String> {
        if self.unwoken.get() {
            return Err(UNWOKEN.to_owned());
        }
        if self.stalled.get() {
            return Err(NO_ANSWER.to_owned());
        }
        let request_id = self.next.get();
        self.next.set(request_id.wrapping_add(1));
        let command = serde_json::to_vec(&command).map_err(|error| error.to_string())?;
        // Each kind of ask is timed on its own, from its send to its answer: what an open's
        // first turn waits on the store for, by what it asked.
        let kind = asked(&command);
        let _asked = tilo_resource::profiling::Phase::start(kind);
        let request = CollabRequest::ResourceCommand {
            request_id,
            command,
        };
        let until = Instant::now()
            .checked_add(ANSWER_WAIT)
            .unwrap_or_else(Instant::now);
        // A connection still joining its route to the store, or with earlier changes still
        // going out, takes the command once it can: the command waits for that as it waits for
        // its answer, the connection read meanwhile so the join goes on.
        loop {
            let sent = self.manager.borrow_mut().try_send(request.clone());
            match sent {
                Ok(()) => break,
                Err(CollabSendError::Unavailable | CollabSendError::Busy)
                    if Instant::now() < until =>
                {
                    let events = self.manager.borrow_mut().poll();
                    self.held.borrow_mut().extend(events);
                    self.wait(
                        Instant::now()
                            .checked_add(SEND_RETRY)
                            .map_or(until, |next| next.min(until)),
                    );
                }
                Err(error) => {
                    return Err(format!("the workspace's store cannot be reached: {error}"));
                }
            }
        }
        let mut woken = true;
        loop {
            let mut answer = None;
            for event in self.manager.borrow_mut().poll() {
                // What the connection delivers says it is answering again.
                self.stalled.set(false);
                match event {
                    CollabEvent::ResourceCommandResult {
                        request_id: answered,
                        result,
                    } if answered == request_id => answer = Some(result),
                    other => self.held.borrow_mut().push_back(other),
                }
            }
            if let Some(answer) = answer {
                if !woken {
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
                self.stalled.set(true);
                tracing::warn!(request_id, kind, "a store command was not answered in time");
                return Err(NO_ANSWER.to_owned());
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
