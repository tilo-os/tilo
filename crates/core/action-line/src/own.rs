//! The line this process was handed to its device's daemon, when it runs one app's own
//! instances, and the call its work continues: what the Rust host of an app asks the device for
//! (`app_cli`'s device changes), over the one connection the daemon gave the process.
//!
//! The daemon hands a line to the process that runs an app's own instances ([`crate::LineClient`])
//! and to no other, so a change a process asks over it is that app's. Work the process runs for a
//! person's call continues that call when the work says so ([`continues`]): the daemon decides the
//! change as the person's, as it decides a child call of an app's own action.

use std::cell::RefCell;
use std::sync::OnceLock;

use tilo_actions::InvocationId;

use crate::LineClient;

/// The line this process was handed.
static OWN: OnceLock<LineClient> = OnceLock::new();

thread_local! {
    /// The call the work running here continues, when one asked for it.
    static CONTINUES: RefCell<Option<Continues>> = const { RefCell::new(None) };
}

/// Whose call a job's work continues: the workspace it runs in, and the invocation that asked for
/// it when one did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Continues {
    /// The workspace the work runs in, by its id.
    pub workspace: String,
    /// The invocation the work continues; `None` for work no call asked for, which the daemon
    /// decided as the app's own.
    pub invocation: Option<InvocationId>,
}

/// Keep the line this process's device handed it. The first line is the process's; a second is
/// dropped.
pub fn keep_own(line: LineClient) {
    let _ = OWN.set(line);
}

/// The line this process's device handed it, when it runs one app's own instances.
#[must_use]
pub fn own_line() -> Option<&'static LineClient> {
    OWN.get()
}

/// Run `work` as the continuation of `invocation`, asked in `workspace`: what a device change it
/// makes is admitted as.
pub fn continues<T>(workspace: &str, invocation: Option<&str>, work: impl FnOnce() -> T) -> T {
    let asked = Continues {
        workspace: workspace.to_owned(),
        invocation: invocation.and_then(|id| id.parse().ok()),
    };
    let before = CONTINUES.with(|held| held.borrow_mut().replace(asked));
    let answer = work();
    CONTINUES.with(|held| *held.borrow_mut() = before);
    answer
}

/// The call the work running here continues, when one asked for it.
#[must_use]
pub fn continues_now() -> Option<Continues> {
    CONTINUES.with(|held| held.borrow().clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_continues_the_call_that_asked_for_it_and_nothing_after() {
        let asked = InvocationId::new();
        assert_eq!(continues_now(), None);
        continues("workspace-a", Some(&asked.to_string()), || {
            assert_eq!(
                continues_now(),
                Some(Continues {
                    workspace: "workspace-a".to_owned(),
                    invocation: Some(asked),
                })
            );
            continues("workspace-b", None, || {
                assert_eq!(
                    continues_now().map(|held| held.workspace),
                    Some("workspace-b".to_owned())
                );
            });
            assert_eq!(
                continues_now().and_then(|held| held.invocation),
                Some(asked),
                "the work around it keeps its own call"
            );
        });
        assert_eq!(continues_now(), None, "nothing outlives the work");
    }

    #[test]
    fn a_call_that_is_no_invocation_continues_none() {
        continues("workspace-a", Some("not-an-invocation"), || {
            assert_eq!(continues_now().and_then(|held| held.invocation), None);
        });
    }
}
