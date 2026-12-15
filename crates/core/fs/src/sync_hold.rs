//! A store's sync held in flight where it enters a span, so a test can call a second sync of the
//! same store meanwhile and see what that one does: wait for the one held, or return.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, mpsc};

use tracing_subscriber::layer::{Context, SubscriberExt as _};
use tracing_subscriber::registry::LookupSpan;

/// What a sync held or the one beside it did.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Seen {
    /// The first sync entered the span and is held there.
    Held,
    /// The second sync waits for the one held.
    Waits,
    /// The second sync returned.
    Returned,
}

/// Holds the first sync that enters `span` on a thread that runs under it ([`Self::run`]).
struct Holding {
    span: &'static str,
    armed: AtomicBool,
    tell: Mutex<mpsc::Sender<Seen>>,
    released: Mutex<mpsc::Receiver<()>>,
}

impl<S: tracing::Subscriber + for<'a> LookupSpan<'a>> tracing_subscriber::Layer<S> for Holding {
    fn on_enter(&self, id: &tracing::span::Id, ctx: Context<'_, S>) {
        let named = ctx
            .metadata(id)
            .is_some_and(|meta| meta.name() == self.span);
        if named && self.armed.swap(false, Ordering::SeqCst) {
            let _ = self.tell.lock().unwrap().send(Seen::Held);
            let _ = self.released.lock().unwrap().recv();
        }
    }

    fn on_event(&self, event: &tracing::Event<'_>, _: Context<'_, S>) {
        let mut message = Message::default();
        event.record(&mut message);
        if message.0.contains("waits for the one under way") {
            let _ = self.tell.lock().unwrap().send(Seen::Waits);
        }
    }
}

#[derive(Default)]
struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        }
    }
}

/// A sync held where it enters a span, and what the threads beside it did.
pub(crate) struct Hold {
    dispatch: tracing::Dispatch,
    seen: Mutex<mpsc::Receiver<Seen>>,
    tell: Mutex<mpsc::Sender<Seen>>,
    release: Mutex<mpsc::Sender<()>>,
}

impl Hold {
    /// Hold the first sync that enters `span` on a thread running under this ([`Self::run`]),
    /// or on a thread a store starts from one.
    pub(crate) fn at(span: &'static str) -> Self {
        let (tell, seen) = mpsc::channel();
        let (release, released) = mpsc::channel();
        let holding = Holding {
            span,
            armed: AtomicBool::new(true),
            tell: Mutex::new(tell.clone()),
            released: Mutex::new(released),
        };
        let dispatch = tracing::Dispatch::new(tracing_subscriber::registry().with(holding));
        Self {
            dispatch,
            seen: Mutex::new(seen),
            tell: Mutex::new(tell),
            release: Mutex::new(release),
        }
    }

    pub(crate) fn run<T>(&self, step: impl FnOnce() -> T) -> T {
        tracing::dispatcher::with_default(&self.dispatch, step)
    }

    /// What was seen next, or `None` when nothing was for as long as a test may hang.
    pub(crate) fn next(&self) -> Option<Seen> {
        self.seen
            .lock()
            .unwrap()
            .recv_timeout(tilo_test_env::hang_bound())
            .ok()
    }

    pub(crate) fn tell(&self, seen: Seen) {
        self.tell.lock().unwrap().send(seen).unwrap();
    }

    /// Let the sync held go.
    pub(crate) fn release(&self) {
        let _ = self.release.lock().unwrap().send(());
    }
}

/// Run `sync` on a thread while another run of it is held in flight where it enters `span`, and
/// answer that second run's result once the first ended. The second must wait for the first: a
/// write made before it was called may be in what the first took, and is on the disk only once
/// the first ended.
pub(crate) fn a_second_sync_beside_one_held<T: Send>(
    span: &'static str,
    sync: impl Fn() -> T + Sync,
) -> T {
    a_sync_beside_one_held(span, || drop(sync()), &sync)
}

/// Run `second` on a thread while `first`, on another, is held in flight where it enters `span`,
/// and answer what `second` did once `first` ended. `second` must wait for `first`: a write made
/// before it was called may be in what `first` took, and is on the disk only once `first` ended.
pub(crate) fn a_sync_beside_one_held<T: Send>(
    span: &'static str,
    first: impl FnOnce() + Send,
    second: impl FnOnce() -> T + Send,
) -> T {
    let hold = Hold::at(span);
    std::thread::scope(|scope| {
        let first = scope.spawn(|| hold.run(first));
        assert_eq!(hold.next(), Some(Seen::Held), "the first sync is held");
        let second = scope.spawn(|| {
            let answer = hold.run(second);
            hold.tell(Seen::Returned);
            answer
        });
        let then = hold.next();
        // Let the first go before failing, so the threads end.
        hold.release();
        assert_eq!(
            then,
            Some(Seen::Waits),
            "a second sync returned while the first, which took its write, was in flight"
        );
        first.join().unwrap();
        second.join().unwrap()
    })
}

/// Whether `sync` reaches `span`, where it is held until this saw it: what a sync that has
/// something to make durable does.
pub(crate) fn reaches(span: &'static str, sync: impl FnOnce() + Send) -> bool {
    let hold = Hold::at(span);
    std::thread::scope(|scope| {
        let ran = scope.spawn(|| {
            hold.run(sync);
            hold.tell(Seen::Returned);
        });
        let seen = hold.next();
        hold.release();
        ran.join().unwrap();
        seen == Some(Seen::Held)
    })
}
