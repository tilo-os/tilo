//! Hold one real provider handoff after its durable write until another
//! classifier checks ownership against that write. Only the next profile on
//! this test host participates, and only its own dispatch can release it.

use super::{PersonServices, ReviewDispatch};
use std::sync::{Mutex, mpsc};
use tilo_lock::MutexRecover as _;
use tokio::sync::{Barrier, Notify, oneshot};

pub(super) struct Interleaving {
    first_two: Barrier,
    saved: Notify,
    reading: Mutex<Option<mpsc::Sender<bool>>>,
    observed: Mutex<Option<oneshot::Sender<bool>>>,
}

impl PersonServices {
    /// True if the classifier encountered a still-locked claim and the service
    /// had not yet notified observers of the write.
    pub fn interleave_profile_claim(&self) -> oneshot::Receiver<bool> {
        let (send, receive) = oneshot::channel();
        *self.inner.device_context_runtime.interleave.lock_recover() = Some(send);
        receive
    }
}

impl ReviewDispatch {
    pub async fn before_classifier(&self, services: &PersonServices, ordinal: u8) {
        let observed = services
            .inner
            .device_context_runtime
            .interleave
            .lock_recover()
            .take();
        if let Some(observed) = observed {
            let _ = self.0.interleave.set(Interleaving {
                first_two: Barrier::new(2),
                saved: Notify::new(),
                reading: Mutex::default(),
                observed: Mutex::new(Some(observed)),
            });
        }
        if ordinal == 3
            && let Some(gate) = self.0.interleave.get()
        {
            gate.saved.notified().await;
        }
    }

    pub async fn after_classifier_check(&self) {
        if let Some(gate) = self.0.interleave.get() {
            gate.first_two.wait().await;
        }
    }
}

impl Interleaving {
    pub(super) fn committed(&self, quiet: bool) {
        let (reading, wait) = mpsc::channel();
        *self.reading.lock_recover() = Some(reading);
        self.saved.notify_one();
        let contended = wait.recv_timeout(tilo_test_env::hang_bound());
        let observed = self.observed.lock_recover().take();
        if let Some(observed) = observed {
            let _ = observed.send(quiet && matches!(contended, Ok(true)));
        }
    }

    pub(super) fn reading(&self, started: &Mutex<bool>) {
        let reading = self.reading.lock_recover().take();
        if let Some(reading) = reading {
            let _ = reading.send(matches!(
                started.try_lock(),
                Err(std::sync::TryLockError::WouldBlock)
            ));
        }
    }
}
