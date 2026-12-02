//! The runs of the presses whose calls this broker delivered, as the device's writer asks them
//! ([`tilo_workspace_service::workspaces::press_runs`]): a run is the call the press made, open
//! while that call is pending here (running, or holding a job it started) and ended once the call
//! ended. No other state is kept: the call's own entries say it.

use tilo_actions::InvocationId;
use tilo_workspace_service::workspaces::press_runs::{PressRun, PressRuns};

use super::AppBrokerState;

impl PressRuns for AppBrokerState {
    fn run(&self, press: &InvocationId) -> PressRun {
        let pending = self.pending_invocations.lock().is_ok_and(|pending| {
            pending
                .values()
                .any(|pending| pending.update.invocation() == *press)
        });
        if pending {
            return PressRun::Open;
        }
        let completed = self.completed_invocations.lock().is_ok_and(|completed| {
            completed
                .values()
                .any(|(_, update)| update.invocation() == *press)
        });
        // The broker keeps its newest answers; the device's record of every call keeps more.
        let recorded = || {
            self.invocations
                .get()
                .and_then(|records| records.ended(press))
                .unwrap_or(false)
        };
        if completed || recorded() {
            PressRun::Ended
        } else {
            PressRun::Unheard
        }
    }
}
