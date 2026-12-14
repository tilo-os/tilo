//! The lifetime of one request on a chooser connection shared by multiple windows.

use std::sync::{Arc, Mutex, PoisonError};

type Withdraw = Box<dyn FnOnce() + Send>;

/// A handle for cancelling a single pick. Make a fresh one for each request.
/// Cancellation before the picker starts is remembered until it registers.
#[derive(Clone, Default)]
pub struct PickCancellation(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    cancelled: bool,
    withdraw: Vec<Withdraw>,
}

impl std::fmt::Debug for PickCancellation {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickCancellation")
            .field("cancelled", &self.is_cancelled())
            .finish_non_exhaustive()
    }
}

impl PickCancellation {
    /// Withdraw the request once. A cancelled request can never be resumed.
    pub fn cancel(&self) {
        let pending = {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            state.cancelled = true;
            std::mem::take(&mut state.withdraw)
        };
        for withdraw in pending {
            withdraw();
        }
    }

    #[must_use]
    pub fn is_cancelled(&self) -> bool {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .cancelled
    }

    /// Register the picker task's withdrawal, running it immediately if its owner
    /// has gone. The callback runs with no lock held and must never block the caller.
    pub fn on_cancel(&self, withdraw: impl FnOnce() + Send + 'static) {
        {
            let mut state = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            if !state.cancelled {
                state.withdraw.push(Box::new(withdraw));
                drop(state);
                return;
            }
        }
        withdraw();
    }
}
