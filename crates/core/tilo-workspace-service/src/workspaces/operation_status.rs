//! What a call that is under way tells whoever follows it while it waits on something no one on
//! this device can hurry: a write that waits for another device of the person to confirm this
//! one. The call's work runs inside [`Shown::around`], what waits deep inside it says so with
//! [`waiting`], and the call's state carries the words for as long as the wait lasts
//! ([`tilo_actions::remote::CONFIRMING_PHASE`]), read by the asker from the state it already
//! follows. Work that runs outside any call shows nothing.

use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

/// What follows the words a call's work shows: called with them as they change, `None` once the
/// wait is over.
type Follow = Box<dyn Fn(Option<&str>) + Send + Sync>;

/// Where the work of one call shows what it waits for: the words it shows now, and what follows
/// them once the call answered that it is under way.
#[derive(Clone, Default)]
pub(in crate::workspaces) struct Shown(Arc<Mutex<(Option<String>, Option<Follow>)>>);

tokio::task_local! {
    static SHOWN: Shown;
}

impl Shown {
    /// Run `work` with what it waits for shown here.
    pub(in crate::workspaces) async fn around<F: Future>(self, work: F) -> F::Output {
        SHOWN.scope(self, work).await
    }

    /// Follow the words the work shows with `follow`: called at once with what it shows now, and
    /// again each time that changes.
    pub(in crate::workspaces) fn follow(&self, follow: Follow) {
        let mut shown = self.0.lock_recover();
        follow(shown.0.as_deref());
        shown.1 = Some(follow);
    }

    fn show(&self, words: Option<String>) {
        let mut shown = self.0.lock_recover();
        shown.0 = words;
        if let Some(follow) = &shown.1 {
            follow(shown.0.as_deref());
        }
    }
}

/// Shows `words` on the call this task runs for, until it is dropped ([`waiting`]).
pub(in crate::workspaces) struct Waiting(Option<Shown>);

impl Drop for Waiting {
    fn drop(&mut self) {
        if let Some(shown) = self.0.take() {
            shown.show(None);
        }
    }
}

/// Show `words` on the call this task's work runs for, while the returned guard lives. Work that
/// runs for no call shows nothing.
pub(in crate::workspaces) fn waiting(words: String) -> Waiting {
    let shown = SHOWN.try_with(Clone::clone).ok();
    if let Some(shown) = &shown {
        shown.show(Some(words));
    }
    Waiting(shown)
}
