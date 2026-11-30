//! Work the session's loop starts whose answer comes later: a signature the device's signer makes,
//! a commit into a workspace's record. The loop never waits for it, so a signer that answers
//! through the loop (or through a page) cannot stall it: the work runs as a task of its own
//! ([`off_loop`]), and whoever asked hears its answer when it lands. An asker off the loop (an
//! app's broker, an agent's step) takes the [`Pending`] answer itself; what the loop does with an
//! answer runs on the pass after it landed ([`Landings::then`]).

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll, Waker};

use tilo_actions::remote::{Pending, PendingPoll, pending};

/// Run `work` as a task of its own, never on the loop that asks: its answer, once it lands. A
/// session with no task to run it on abandons the answer, which its asker hears.
///
/// Natively the task runs on the app runtime's thread, so `work` and its answer move there
/// ([`tilo_rt::MaybeSend`]). A page has one thread, and what a write holds there — the
/// workspace's store, its device key — stays on it, so the task there is a turn of the page's own
/// queue ([`tilo_rt::spawn_task`]): the work still starts after the loop that asked had its turn.
pub(crate) fn off_loop<T: tilo_rt::MaybeSend + 'static>(
    work: impl Future<Output = T> + tilo_rt::MaybeSend + 'static,
) -> Pending<T> {
    let (done, answer) = pending();
    let run = async move { done.complete(work.await) };
    #[cfg(target_family = "wasm")]
    tilo_rt::spawn_task(run);
    #[cfg(not(target_family = "wasm"))]
    match tilo_rt::try_app() {
        Ok(runtime) => {
            runtime.spawn(run);
        }
        Err(error) => tracing::warn!(%error, "no task runs the work: its asker hears no answer"),
    }
    answer
}

/// What the loop does with answers still to land, each on the first pass after its answer did.
pub(crate) struct Landings {
    waiting: RefCell<Vec<Box<dyn FnMut() -> bool>>>,
    wake: tilo_service::Wake,
}

impl Landings {
    /// Landings that wake the loop with `wake` as an answer lands.
    pub(crate) fn new(wake: tilo_service::Wake) -> Self {
        Self {
            waiting: RefCell::default(),
            wake,
        }
    }

    /// Run `then` on the loop with `answer` once it landed, `None` when its producer gave it up.
    pub(crate) fn then<T: Send + 'static>(
        &self,
        answer: Pending<T>,
        then: impl FnOnce(Option<T>) + 'static,
    ) {
        let (landed, mut here) = pending();
        let wake = self.wake.clone();
        answer.then(move |answer| {
            if let Some(answer) = answer {
                landed.complete(answer);
            } else {
                drop(landed);
            }
            wake();
        });
        let mut then = Some(then);
        self.waiting.borrow_mut().push(Box::new(move || {
            let answer = match here.poll_ready() {
                PendingPoll::Waiting => return false,
                PendingPoll::Ready(answer) => Some(answer),
                PendingPoll::Abandoned => None,
            };
            if let Some(then) = then.take() {
                then(answer);
            }
            true
        }));
    }

    /// Run what waits on answers that land while the session ends, for up to `patience`: a
    /// workspace made on this session is founded off the loop, and the writes that end the session
    /// need it held.
    pub(crate) fn settle(&self, patience: std::time::Duration) {
        #[cfg(target_family = "wasm")]
        {
            let _ = patience;
            self.land();
        }
        #[cfg(not(target_family = "wasm"))]
        {
            let deadline = std::time::Instant::now().checked_add(patience);
            while !self.waiting.borrow().is_empty() {
                self.land();
                let overdue = deadline.is_none_or(|deadline| std::time::Instant::now() >= deadline);
                if self.waiting.borrow().is_empty() || overdue {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }

    /// Run what waits on an answer that landed since the last pass: called once per pass.
    pub(crate) fn land(&self) {
        let mut waiting = std::mem::take(&mut *self.waiting.borrow_mut());
        // What runs here may wait on another answer, which joins the list it is taken from.
        waiting.retain_mut(|landed| !landed());
        let mut held = self.waiting.borrow_mut();
        waiting.append(&mut held);
        *held = waiting;
    }
}

// Off-loop work on a workspace's records, which the loop takes up once it is done.

/// What a write came to: done, or why the workspace took nothing of it — a change the
/// workspace's rules refused named as a server's refusal of a change names it.
pub(crate) type Written = Result<(), tilo_peer_state::owner::WriteRefusal>;

/// Work under way off the loop, answering `T` once it is done.
pub(crate) struct Polled<T> {
    answer: Option<Pending<T>>,
    /// What the work came to when the task running it went away without answering.
    gone: Option<Box<dyn FnOnce() -> T>>,
    waker: Waker,
}

/// One write under way ([`crate::engine::Engine::write_resource`]).
pub(crate) type Writing = Polled<Written>;

impl Writing {
    /// `write`, run off the loop, which `wake` wakes once it is done.
    pub(crate) fn write(
        wake: tilo_service::Wake,
        write: impl Future<Output = Written> + tilo_rt::MaybeSend + 'static,
    ) -> Self {
        Self::new(wake, write, || {
            Err(tilo_peer_state::owner::WriteRefusal::Refused(
                "the write's task stopped before it answered".to_owned(),
            ))
        })
    }
}

impl<T: tilo_rt::MaybeSend + 'static> Polled<T> {
    /// Start `work` off the loop; `wake` wakes the loop once it is done, and `gone` is its answer
    /// should the task running it stop first.
    pub(crate) fn new(
        wake: tilo_service::Wake,
        work: impl Future<Output = T> + tilo_rt::MaybeSend + 'static,
        gone: impl FnOnce() -> T + 'static,
    ) -> Self {
        Self {
            answer: Some(crate::landing::off_loop(work)),
            gone: Some(Box::new(gone)),
            waker: Waker::from(Arc::new(Wakes(wake))),
        }
    }

    /// What the work came to, waiting for it: what the session does as it ends, when the write the
    /// person's last change made must reach the workspace. `None` when the task never answered.
    pub(crate) fn finish(&mut self, patience: std::time::Duration) -> Option<T> {
        self.answer
            .take()
            .and_then(|answer| answer.wait_timeout(patience).ok().flatten())
    }

    /// What the work came to, once it is done; `None` while it is under way. Work that answered
    /// is not asked again.
    pub(crate) fn done(&mut self) -> Option<T> {
        let Some(answer) = self.answer.as_mut() else {
            return self.take_gone();
        };
        match Pin::new(answer).poll(&mut Context::from_waker(&self.waker)) {
            Poll::Ready(Some(done)) => {
                self.answer = None;
                Some(done)
            }
            Poll::Ready(None) => {
                self.answer = None;
                self.take_gone()
            }
            Poll::Pending => None,
        }
    }

    /// What the work came to, waiting at most `patience` for it on this thread; `None` while it is
    /// still under way. Work that answered is not asked again.
    pub(crate) fn within(&mut self, patience: std::time::Duration) -> Option<T> {
        if patience.is_zero() {
            return self.done();
        }
        let Some(answer) = self.answer.take() else {
            return self.take_gone();
        };
        match answer.wait_timeout(patience) {
            Ok(Some(done)) => Some(done),
            Ok(None) => self.take_gone(),
            Err(still) => {
                self.answer = Some(still);
                None
            }
        }
    }

    /// What the work came to when the task running it went away before answering.
    fn take_gone(&mut self) -> Option<T> {
        self.gone.take().map(|gone| gone())
    }
}

/// The loop's wake, as a waker.
struct Wakes(tilo_service::Wake);

impl std::task::Wake for Wakes {
    fn wake(self: Arc<Self>) {
        (self.0)();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Barrier, Mutex, mpsc};
    use std::time::Duration;

    use super::Writing;

    /// A write the store is slow to take does not hold the loop that started it: the loop gets
    /// its turn back at once, is woken when the write is done, and takes the answer then.
    #[test]
    fn a_slow_write_runs_off_the_loop_and_wakes_it_when_done() {
        let (rings, heard) = mpsc::channel();
        let rings = Mutex::new(rings);
        let wake: tilo_service::Wake = Arc::new(move || {
            let _ = rings.lock().map(|rings| rings.send(()));
        });
        // The store answers only once the loop has had its turn back: a write run on the loop
        // would never get past this.
        let turn_back = Arc::new(Barrier::new(2));
        let store = Arc::clone(&turn_back);
        let mut writing = Writing::write(wake, async move {
            store.wait();
            Err(tilo_peer_state::owner::WriteRefusal::Refused(
                "refused".to_owned(),
            ))
        });
        assert!(writing.done().is_none(), "the write is still under way");
        turn_back.wait();
        heard
            .recv_timeout(Duration::from_secs(10))
            .expect("the loop is woken once the write is done");
        assert!(
            matches!(
                writing.done(),
                Some(Err(tilo_peer_state::owner::WriteRefusal::Refused(why))) if why == "refused"
            ),
            "the loop takes the write's answer"
        );
    }
}
