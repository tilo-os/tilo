//! The runs of people's presses, as the device that writes for them knows them: a change under a
//! press is the person's only while the run the press started is open here.
//!
//! A press is an act the person's device signed ([`SignedInvocation::pressed_in`]). Its
//! signature holds for [`INVOCATION_SIGNATURE_TOLERANCE_NS`] either way, so the signature alone
//! would let whoever holds the act attach it to new calls for minutes after the press. The device
//! that runs the call the press made knows when that call ends, so it is the one that bounds it:
//! the broker that delivered the call serves its runs here ([`Workspaces::serve_press_runs`]),
//! and the writer asks before it admits a call as the press's ([`Workspaces::press_run`]).
//!
//! The runs are the broker's own state, never a copy: a run opens when the broker takes the call
//! the press made, stays open while that call runs or holds a job, and ends with the call. A press
//! in a window whose instance runs the action itself reaches no broker, so nothing here sees its
//! run end: it lasts [`WINDOW_PRESS_RUN_NS`] from its signed time. Other holders, which see none
//! of this, keep the signed-time bound of [`PRESS_RUN_LIMIT_NS`].
//!
//! [`SignedInvocation::pressed_in`]: tilo_actions::remote::SignedInvocation::pressed_in
//! [`INVOCATION_SIGNATURE_TOLERANCE_NS`]: tilo_actions::remote::signed_invocation::INVOCATION_SIGNATURE_TOLERANCE_NS
//! [`PRESS_RUN_LIMIT_NS`]: tilo_actions::remote::signed_invocation::PRESS_RUN_LIMIT_NS
//! [`WINDOW_PRESS_RUN_NS`]: tilo_actions::remote::signed_invocation::WINDOW_PRESS_RUN_NS

use std::sync::{Arc, RwLock, Weak};

use tilo_actions::InvocationId;
use tilo_lock::RwLockRecover as _;

use super::Workspaces;

/// How the run of a press stands at the device that writes for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PressRun {
    /// The call the press made runs here, or holds a job that runs: what it writes is the
    /// person's.
    Open,
    /// The call the press made ran here and ended: nothing more is the press's.
    Ended,
    /// No call of the press's ran here: a press in a window whose instance runs the action
    /// itself, which no broker delivered, still within the bound such a press lasts.
    Unheard,
    /// No call of the press's ran here, and the bound such a press lasts passed: what is written
    /// under it is the app's own, and asks as the app's.
    Lapsed,
}

impl PressRun {
    /// Whether a write or a call under the press is still the person's.
    #[must_use]
    pub const fn covers(self) -> bool {
        matches!(self, Self::Open | Self::Unheard)
    }
}

/// What knows the runs of the presses whose calls this device delivered: its broker.
pub trait PressRuns: Send + Sync {
    /// How the run of the press whose act names `press` stands.
    fn run(&self, press: &InvocationId) -> PressRun;
}

/// The runs this device's broker serves, while it does: a broker that stops lets go of them.
#[derive(Default)]
pub(crate) struct Served(RwLock<Option<Weak<dyn PressRuns>>>);

impl Workspaces {
    /// Serve the runs of the presses whose calls `runs` delivers, in place of any served before.
    pub fn serve_press_runs(&self, runs: &Arc<dyn PressRuns>) {
        *self.inner.press_runs.0.write_recover() = Some(Arc::downgrade(runs));
    }

    /// How the run of the press whose act names `press` stands, issued at `issued_ns`, at
    /// `now_ns`: ended once [`PRESS_RUN_LIMIT_NS`] passed, however long its call runs, and, for
    /// a press no broker here delivered, lapsed once [`WINDOW_PRESS_RUN_NS`] passed.
    ///
    /// [`PRESS_RUN_LIMIT_NS`]: tilo_actions::remote::signed_invocation::PRESS_RUN_LIMIT_NS
    /// [`WINDOW_PRESS_RUN_NS`]: tilo_actions::remote::signed_invocation::WINDOW_PRESS_RUN_NS
    #[must_use]
    pub fn press_run(&self, press: &InvocationId, issued_ns: u64, now_ns: u64) -> PressRun {
        use tilo_actions::remote::signed_invocation::{PRESS_RUN_LIMIT_NS, WINDOW_PRESS_RUN_NS};
        let runs = self.inner.press_runs.0.read_recover().clone();
        let run = runs
            .and_then(|runs| runs.upgrade())
            .map_or(PressRun::Unheard, |runs| runs.run(press));
        let age = now_ns.saturating_sub(issued_ns);
        match run {
            PressRun::Open if age > PRESS_RUN_LIMIT_NS => PressRun::Ended,
            PressRun::Unheard if age > WINDOW_PRESS_RUN_NS => PressRun::Lapsed,
            run => run,
        }
    }
}
