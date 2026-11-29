//! A value an [`ActionProvider`](super::ActionProvider) produces later.
//!
//! Some answers need the owner of an action — an application that must
//! re-resolve a live directory row — and must not block the caller while it
//! does. [`Pending`] is that answer's receiving end, usable three ways
//! without tying the vocabulary to an async runtime: poll it from a frame
//! loop ([`Pending::poll_ready`]), await it (it is a [`Future`]), or attach a
//! continuation ([`Pending::then`]). Answers available immediately are
//! [`Pending::ready`].

use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Condvar, Mutex, PoisonError, Weak};
use std::task::{Context, Poll, Waker};
use std::time::Duration;
use tilo_lock::MutexRecover as _;

type Continuation<T> = Box<dyn FnOnce(Option<T>) + Send>;
/// Whether whoever a continuation hands the answer to still wants it.
type Interest = Box<dyn Fn() -> bool + Send>;

enum State<T> {
    Waiting {
        waker: Option<Waker>,
        then: Option<Continuation<T>>,
        /// Set with a continuation that only forwards the answer, so that
        /// abandoning the far end abandons this one too.
        interest: Option<Interest>,
    },
    /// Completed (`Some`) or abandoned by its producer (`None`).
    Done(Option<T>),
    Taken,
}

struct Slot<T> {
    state: Mutex<State<T>>,
    settled: Condvar,
    /// Wakes [`Completer::abandoned`] when the receiving end goes away.
    abandon: Arc<AbandonSignal>,
}

/// Where the receiving end of a [`Pending`] reports that it went away.
///
/// It is shared by the slot and the [`Pending`] that reads it, but holds no
/// reference to the slot itself: the producer decides abandonment by the
/// slot's strong count, which a wake-up must not inflate.
#[derive(Default)]
struct AbandonSignal {
    wake: Mutex<AbandonWake>,
}

#[derive(Default)]
struct AbandonWake {
    /// The task waiting in [`Completer::abandoned`].
    waker: Option<Waker>,
    /// The signal of the answer this one forwards to
    /// through [`Pending::map`]: dropping the mapped answer may abandon that one.
    upstream: Option<Arc<AbandonSignal>>,
}

impl AbandonSignal {
    fn register(&self, waker: &Waker) {
        let mut wake = self.wake.lock_recover();
        if !wake
            .waker
            .as_ref()
            .is_some_and(|current| current.will_wake(waker))
        {
            wake.waker = Some(waker.clone());
        }
    }

    fn forward_to(&self, upstream: Arc<Self>) {
        self.wake.lock_recover().upstream = Some(upstream);
    }

    /// Wake whoever waits on this answer's abandonment, and on every answer
    /// it forwards to. The waiter re-checks, so a wake that turns out not
    /// to abandon anything is harmless.
    fn wake(&self) {
        let (waker, upstream) = {
            let wake = self.wake.lock_recover();
            (wake.waker.clone(), wake.upstream.clone())
        };
        if let Some(waker) = waker {
            waker.wake();
        }
        if let Some(upstream) = upstream {
            upstream.wake();
        }
    }
}

/// Held by a [`Pending`] after its slot: dropping the `Pending` first
/// releases the slot, then wakes the producer, which then observes the
/// lower strong count.
struct AbandonOnDrop(Arc<AbandonSignal>);

impl Drop for AbandonOnDrop {
    fn drop(&mut self) {
        self.0.wake();
    }
}

impl<T> Slot<T> {
    fn settle(&self, value: Option<T>) {
        let mut state = self.state.lock_recover();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Waiting {
                then: Some(then), ..
            } => {
                drop(state);
                then(value);
            }
            State::Waiting {
                waker, then: None, ..
            } => {
                *state = State::Done(value);
                drop(state);
                self.settled.notify_all();
                if let Some(waker) = waker {
                    waker.wake();
                }
            }
            already => *state = already,
        }
    }

    /// Whether nobody can observe this answer any more. `own` is how many
    /// strong references the asking side itself holds.
    fn abandoned(slot: &Arc<Self>, own: usize) -> bool {
        if Arc::strong_count(slot) > own {
            return false;
        }
        let state = slot.state.lock_recover();
        match &*state {
            State::Waiting {
                then: Some(_),
                interest,
                ..
            } => interest.as_ref().is_some_and(|wanted| !wanted()),
            State::Waiting { then: None, .. } | State::Done(_) | State::Taken => true,
        }
    }
}

/// The producing end of a [`Pending`]. Dropping it without completing
/// abandons the answer, which the receiving end observes.
pub struct Completer<T> {
    slot: Option<Arc<Slot<T>>>,
}

/// The receiving end: an answer that may not exist yet.
pub struct Pending<T> {
    // Field order matters: `slot` drops before `_abandon` wakes the
    // producer, so the producer sees the slot released.
    slot: Arc<Slot<T>>,
    _abandon: AbandonOnDrop,
}

#[must_use]
pub fn pending<T>() -> (Completer<T>, Pending<T>) {
    let abandon = Arc::new(AbandonSignal::default());
    let slot = Arc::new(Slot {
        state: Mutex::new(State::Waiting {
            waker: None,
            then: None,
            interest: None,
        }),
        settled: Condvar::new(),
        abandon: Arc::clone(&abandon),
    });
    (
        Completer {
            slot: Some(Arc::clone(&slot)),
        },
        Pending {
            slot,
            _abandon: AbandonOnDrop(abandon),
        },
    )
}

impl<T> Completer<T> {
    /// Whether nobody is waiting any more: the [`Pending`] was dropped —
    /// or, through [`Pending::map`], the mapped answer was — so the work
    /// behind this answer may be skipped.
    #[must_use]
    pub fn is_abandoned(&self) -> bool {
        self.slot
            .as_ref()
            .is_none_or(|slot| Slot::abandoned(slot, 1))
    }

    /// Resolves once nobody can observe the answer any more — what
    /// [`Self::is_abandoned`] reports, as a future, so work behind the
    /// answer can stop the moment its asker goes away instead of checking
    /// on a timer. Runtime-agnostic: dropping the [`Pending`] (or, through
    /// [`Pending::map`], the mapped answer) wakes it. An answer handed to a
    /// plain [`Pending::then`] continuation is always wanted, so this never
    /// resolves for it.
    pub fn abandoned(&self) -> Abandoned<'_, T> {
        Abandoned { completer: self }
    }

    /// Deliver the answer. A continuation attached with
    /// [`Pending::then`] runs here, on the completing thread.
    pub fn complete(mut self, value: T) {
        if let Some(slot) = self.slot.take() {
            slot.settle(Some(value));
        }
    }
}

impl<T> Drop for Completer<T> {
    fn drop(&mut self) {
        if let Some(slot) = self.slot.take() {
            slot.settle(None);
        }
    }
}

/// [`Completer::abandoned`] — resolves once the answer is unobservable.
#[must_use = "a future does nothing unless awaited"]
pub struct Abandoned<'a, T> {
    completer: &'a Completer<T>,
}

impl<T> Future for Abandoned<'_, T> {
    type Output = ();

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<()> {
        let Some(slot) = self.completer.slot.as_ref() else {
            return Poll::Ready(());
        };
        if Slot::abandoned(slot, 1) {
            return Poll::Ready(());
        }
        slot.abandon.register(context.waker());
        // The receiving end may have gone between the check and the
        // registration; it woke nobody then, so look again.
        if Slot::abandoned(slot, 1) {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }
}

/// What [`Pending::poll_ready`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum PendingPoll<T> {
    Ready(T),
    Waiting,
    /// The producer went away without answering.
    Abandoned,
}

#[cfg(feature = "answer-reads")]
impl Pending<()> {
    /// This change, or `bound` passing without one, whichever comes first: the bounded wait
    /// [`ActionProvider::next_change`](super::ActionProvider::next_change) promises, for a
    /// provider whose call may stand still for hours (one waiting for its person's yes). The
    /// change itself is let go of once either comes, so its producer sees nobody waits on it.
    #[must_use]
    pub fn or_after(self, bound: Duration) -> Self {
        let (looked, again) = pending();
        // A part that ends while the change is still waited for ends the wait with it: what the
        // change reads may be kept by the part, which the task outlives. A page's part is the
        // page, so there the wait ends only with the change or the bound.
        let ended = tilo_rt::part_ended();
        drop(tilo_rt::app().spawn(async move {
            let mut change = self;
            let mut passed = std::pin::pin!(tilo_rt::sleep(bound));
            let mut ended = std::pin::pin!(ended);
            std::future::poll_fn(|cx| {
                if Pin::new(&mut change).poll(cx).is_ready() {
                    return Poll::Ready(());
                }
                if passed.as_mut().poll(cx).is_ready() {
                    return Poll::Ready(());
                }
                ended.as_mut().poll(cx)
            })
            .await;
            drop(change);
            looked.complete(());
        }));
        again
    }
}

impl<T> Pending<T> {
    /// An answer that is already known.
    #[must_use]
    pub fn ready(value: T) -> Self {
        let abandon = Arc::new(AbandonSignal::default());
        Self {
            slot: Arc::new(Slot {
                state: Mutex::new(State::Done(Some(value))),
                settled: Condvar::new(),
                abandon: Arc::clone(&abandon),
            }),
            _abandon: AbandonOnDrop(abandon),
        }
    }

    /// Take the answer if it has arrived, without waiting.
    pub fn poll_ready(&mut self) -> PendingPoll<T> {
        let mut state = self.slot.state.lock_recover();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Done(Some(value)) => PendingPoll::Ready(value),
            State::Done(None) | State::Taken => PendingPoll::Abandoned,
            waiting @ State::Waiting { .. } => {
                *state = waiting;
                PendingPoll::Waiting
            }
        }
    }

    /// Block the calling thread until the answer arrives, however long that takes. For threads
    /// that do not drive the answer's producer.
    pub fn wait(mut self) -> Option<T> {
        loop {
            match self.wait_timeout(Duration::from_secs(3600)) {
                Ok(answer) => return answer,
                Err(waiting) => self = waiting,
            }
        }
    }

    /// Block the calling thread until the answer arrives or `timeout`
    /// passes. For threads that do not drive the answer's producer.
    pub fn wait_timeout(mut self, timeout: Duration) -> Result<Option<T>, Self> {
        let deadline = tilo_clock::now().checked_add(timeout);
        let mut state = self.slot.state.lock_recover();
        loop {
            if !matches!(*state, State::Waiting { .. }) {
                drop(state);
                return Ok(match self.poll_ready() {
                    PendingPoll::Ready(value) => Some(value),
                    PendingPoll::Waiting | PendingPoll::Abandoned => None,
                });
            }
            let remaining = deadline.map_or(timeout, |deadline| {
                deadline.saturating_duration_since(tilo_clock::now())
            });
            if remaining.is_zero() {
                drop(state);
                return Err(self);
            }
            state = self
                .slot
                .settled
                .wait_timeout(state, remaining)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Run `then` with the answer once it exists — immediately if it
    /// already does. `None` means the producer abandoned it.
    pub fn then(self, then: impl FnOnce(Option<T>) + Send + 'static) {
        self.then_while(then, None);
    }

    /// [`Self::then`], for as long as `wanted` says whoever `then` answers still wants the answer:
    /// once it says no, the producer sees the answer abandoned ([`Completer::is_abandoned`]) and may
    /// stop the work behind it. `then` still runs with whatever the producer answers then.
    pub fn then_while_wanted(
        self,
        then: impl FnOnce(Option<T>) + Send + 'static,
        wanted: impl Fn() -> bool + Send + 'static,
    ) {
        self.then_while(then, Some(Box::new(wanted)));
    }

    fn then_while(self, then: impl FnOnce(Option<T>) + Send + 'static, interest: Option<Interest>) {
        let mut state = self.slot.state.lock_recover();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Waiting { waker, .. } => {
                *state = State::Waiting {
                    waker,
                    then: Some(Box::new(then)),
                    interest,
                };
            }
            State::Done(value) => {
                drop(state);
                then(value);
            }
            State::Taken => {
                drop(state);
                then(None);
            }
        }
    }
}

impl<T: Send + 'static> Pending<T> {
    /// The answer, transformed once it arrives.
    #[must_use]
    pub fn map<U: Send + 'static>(self, map: impl FnOnce(T) -> U + Send + 'static) -> Pending<U> {
        let (completer, mapped) = pending();
        // Dropping the mapped answer wakes whoever waits on this one's
        // abandonment, which `wanted` then reports.
        mapped
            .slot
            .abandon
            .forward_to(Arc::clone(&self.slot.abandon));
        let far_end = completer.slot.as_ref().map(Arc::downgrade);
        // Upgrading adds one reference to the completer's own.
        let wanted = move || {
            far_end
                .as_ref()
                .and_then(Weak::upgrade)
                .is_some_and(|slot| !Slot::abandoned(&slot, 2))
        };
        self.then_while(
            move |value| {
                if let Some(value) = value {
                    completer.complete(map(value));
                }
            },
            Some(Box::new(wanted)),
        );
        mapped
    }
}

impl<T> Future for Pending<T> {
    /// `None` if the producer abandoned the answer.
    type Output = Option<T>;

    fn poll(self: Pin<&mut Self>, context: &mut Context<'_>) -> Poll<Option<T>> {
        let this = self.get_mut();
        let mut state = this.slot.state.lock_recover();
        match std::mem::replace(&mut *state, State::Taken) {
            State::Done(value) => Poll::Ready(value),
            State::Taken => Poll::Ready(None),
            State::Waiting { then, interest, .. } => {
                *state = State::Waiting {
                    waker: Some(context.waker().clone()),
                    then,
                    interest,
                };
                Poll::Pending
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts how often a producer waiting on abandonment is woken.
    struct CountingWaker(std::sync::atomic::AtomicUsize);

    impl std::task::Wake for CountingWaker {
        fn wake(self: Arc<Self>) {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        }
    }

    impl CountingWaker {
        fn woken(&self) -> usize {
            self.0.load(std::sync::atomic::Ordering::SeqCst)
        }
    }

    tilo_test_env::scenario! {
        fn a_pending_answer_wakes_whoever_waits_on_it;

        phase a_pending_answer_resolves_however_it_is_waited_on;
        // A pending answer is polled, awaited or continued; dropping a mapped answer abandons the
        // original; waiting across threads sees the answer or times out; a ready answer resolves as a
        // future without a runtime.
        // Runs each phase below in order; every phase builds its own fixture.
        {
            a_pending_answer_is_polled_awaited_or_continued();
            dropping_a_mapped_answer_abandons_the_original();
            waiting_across_threads_sees_the_answer_or_times_out();
            a_ready_answer_resolves_as_a_future_without_a_runtime();
        }

        phase dropping_the_asker_wakes_a_producer_waiting_on_abandonment;
        // The producer of an answer learns that its asker went away the moment
        // it does, as a wake-up rather than by checking again later: dropping
        // the answer, or the answer mapped from it, wakes
        // [`Completer::abandoned`]; an answer a plain continuation took stays
        // wanted. No runtime is involved.
        {
            let counter = Arc::new(CountingWaker(std::sync::atomic::AtomicUsize::new(0)));
            let waker = Waker::from(Arc::clone(&counter));
            let mut context = Context::from_waker(&waker);

            let (completer, answer) = pending::<u8>();
            let mut abandoned = std::pin::pin!(completer.abandoned());
            assert_eq!(abandoned.as_mut().poll(&mut context), Poll::Pending);
            assert_eq!(counter.woken(), 0, "nothing happened yet");
            drop(answer);
            assert_eq!(counter.woken(), 1, "dropping the answer wakes its producer");
            assert_eq!(abandoned.as_mut().poll(&mut context), Poll::Ready(()));

            let (completer, answer) = pending::<u8>();
            let mapped = answer.map(|value| value.saturating_add(1));
            let mut abandoned = std::pin::pin!(completer.abandoned());
            assert_eq!(abandoned.as_mut().poll(&mut context), Poll::Pending);
            let before = counter.woken();
            drop(mapped);
            assert!(
                counter.woken() > before,
                "dropping the mapped answer wakes the original producer"
            );
            assert_eq!(abandoned.as_mut().poll(&mut context), Poll::Ready(()));

            let (completer, answer) = pending::<u8>();
            answer.then(|_| {});
            let mut abandoned = std::pin::pin!(completer.abandoned());
            assert_eq!(
                abandoned.as_mut().poll(&mut context),
                Poll::Pending,
                "a plain continuation always wants the answer"
            );

            let (completer, answer) = pending::<u8>();
            drop(answer);
            let mut abandoned = std::pin::pin!(completer.abandoned());
            assert_eq!(
                abandoned.as_mut().poll(&mut context),
                Poll::Ready(()),
                "an answer dropped before anyone waited is already abandoned"
            );
        }

        phase a_producer_on_another_thread_wakes_when_the_asker_drops_the_answer;
        // A producer on another thread wakes as soon as the asker drops the
        // answer, with nothing polling in between.
        {
            let (completer, answer) = pending::<u8>();
            let (parked, ready) = std::sync::mpsc::channel();
            let producer = std::thread::spawn(move || {
                struct Unpark(std::thread::Thread);
                impl std::task::Wake for Unpark {
                    fn wake(self: Arc<Self>) {
                        self.0.unpark();
                    }
                }
                let waker = Waker::from(Arc::new(Unpark(std::thread::current())));
                let mut context = Context::from_waker(&waker);
                let mut abandoned = std::pin::pin!(completer.abandoned());
                let mut announced = false;
                let deadline = tilo_test_env::hang_deadline();
                loop {
                    if abandoned.as_mut().poll(&mut context).is_ready() {
                        return true;
                    }
                    if !announced {
                        parked.send(()).expect("announce parking");
                        announced = true;
                    }
                    let remaining = deadline.saturating_duration_since(tilo_clock::now());
                    if remaining.is_zero() {
                        return false;
                    }
                    std::thread::park_timeout(remaining);
                }
            });
            ready
                .recv_timeout(tilo_test_env::hang_bound())
                .expect("the producer waits");
            drop(answer);
            assert!(
                producer.join().expect("producer thread"),
                "the producer saw its asker go away"
            );
        }
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "test phase: arithmetic on small fixed test values cannot overflow"
    )]
    fn a_pending_answer_is_polled_awaited_or_continued() {
        let (completer, mut answer) = pending::<u32>();
        assert_eq!(answer.poll_ready(), PendingPoll::Waiting);
        completer.complete(7);
        assert_eq!(answer.poll_ready(), PendingPoll::Ready(7));
        assert_eq!(answer.poll_ready(), PendingPoll::Abandoned);

        let (completer, answer) = pending::<u32>();
        let doubled = answer.map(|value| value * 2);
        completer.complete(21);
        assert_eq!(doubled.wait_timeout(Duration::ZERO).ok(), Some(Some(42)));

        let (completer, mut answer) = pending::<u32>();
        drop(completer);
        assert_eq!(answer.poll_ready(), PendingPoll::Abandoned);
    }

    #[allow(
        clippy::arithmetic_side_effects,
        reason = "test phase: arithmetic on small fixed test values cannot overflow"
    )]
    fn dropping_a_mapped_answer_abandons_the_original() {
        let (completer, answer) = pending::<u32>();
        let mapped = answer.map(|value| value + 1);
        assert!(!completer.is_abandoned());
        drop(mapped);
        assert!(completer.is_abandoned());

        let (completer, answer) = pending::<u32>();
        answer.then(|_| {});
        assert!(
            !completer.is_abandoned(),
            "a plain continuation always wants the answer"
        );

        let wanted = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let heard = Arc::new(Mutex::new(None));
        let (completer, answer) = pending::<u32>();
        answer.then_while_wanted(
            {
                let heard = Arc::clone(&heard);
                move |value| *heard.lock_recover() = Some(value)
            },
            {
                let wanted = Arc::clone(&wanted);
                move || wanted.load(std::sync::atomic::Ordering::SeqCst)
            },
        );
        assert!(!completer.is_abandoned(), "wanted while its asker wants it");
        wanted.store(false, std::sync::atomic::Ordering::SeqCst);
        assert!(
            completer.is_abandoned(),
            "abandoned once its asker stops wanting it"
        );
        drop(completer);
        assert_eq!(
            *heard.lock_recover(),
            Some(None),
            "the continuation hears it was given up"
        );
    }

    fn waiting_across_threads_sees_the_answer_or_times_out() {
        let (completer, answer) = pending::<&'static str>();
        let answer = answer
            .wait_timeout(Duration::from_millis(10))
            .expect_err("nothing has answered yet");
        let producer = std::thread::spawn(move || completer.complete("done"));
        assert_eq!(
            answer.wait_timeout(tilo_test_env::hang_bound()).ok(),
            Some(Some("done"))
        );
        producer.join().expect("producer thread");
    }

    fn a_ready_answer_resolves_as_a_future_without_a_runtime() {
        let waker = Waker::noop();
        let mut context = Context::from_waker(waker);
        let mut ready = Pending::ready(3_u8);
        assert_eq!(
            Pin::new(&mut ready).poll(&mut context),
            Poll::Ready(Some(3))
        );
        let (completer, mut waiting) = pending::<u8>();
        assert_eq!(Pin::new(&mut waiting).poll(&mut context), Poll::Pending);
        completer.complete(4);
        assert_eq!(
            Pin::new(&mut waiting).poll(&mut context),
            Poll::Ready(Some(4))
        );
    }

    /// A follow of a call that stands still for hours (one waiting for its person) is answered
    /// within its bound, and lets go of the change it waited on, so the producer drops its
    /// watcher; a change that comes first answers it at once.
    #[cfg(feature = "answer-reads")]
    #[test]
    fn a_wait_for_a_change_ends_within_its_bound_and_lets_the_change_go() {
        let (watcher, change) = pending::<()>();
        let bounded = change.or_after(Duration::from_millis(50));
        assert!(
            bounded.wait_timeout(Duration::from_secs(10)).is_ok(),
            "nothing changed, and the wait still ends within its bound"
        );
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while !watcher.is_abandoned() {
            assert!(
                std::time::Instant::now() < deadline,
                "the change waited on is let go once the bound passed"
            );
            std::thread::sleep(Duration::from_millis(1));
        }

        let (watcher, change) = pending::<()>();
        let bounded = change.or_after(Duration::from_secs(3600));
        watcher.complete(());
        assert!(
            bounded.wait_timeout(Duration::from_secs(10)).is_ok(),
            "a change that comes first answers the wait at once"
        );
    }
}
