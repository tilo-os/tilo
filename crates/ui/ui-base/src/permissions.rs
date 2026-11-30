//! What the person at a window may do: the device's verdicts as the window keeps them live with
//! [`tilo_actions::verdicts`]; the toolkit wakes its loops when they
//! change from outside.

/// Who a member is, what kind of action a grant reaches and the set of kinds it names: plain
/// values of the action model, which the toolkit names without the collaboration model.
pub use tilo_action_types::{ActionKind, KindSet};
pub use tilo_member_types::{Acting, MemberId};

/// The workspace's policy over its published tree, which a device decides a window's actions
/// with: a member's role, and the grant a path carries.
#[cfg(feature = "model")]
pub use tilo_action_policy as policy;
#[cfg(feature = "model")]
pub use tilo_action_policy::{Grantee, Role, TreePath};

#[cfg(feature = "model")]
pub use tilo_actions::verdicts::*;

/// Wake `wake` whenever something outside the verdicts follow changes, for as long as its scope
/// is open.
#[cfg(all(feature = "native", feature = "model"))]
pub fn wake_loop_on_outside_change(wake: crate::wake::WakeHandle) {
    tilo_actions::verdicts::wake_on_outside_change(move || {
        if !wake.is_active() {
            return false;
        }
        wake.wake();
        true
    });
}
