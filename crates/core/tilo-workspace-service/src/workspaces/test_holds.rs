//! Steps of the service a test holds, so it can land something else at that point: a write of a
//! record between the copy it changed and its keep, or a join before it dials. Each hold is
//! armed for one step, named by its key, and caught by the first step that passes it.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use tokio::sync::watch;

struct Pending {
    id: u64,
    key: String,
    reached: watch::Sender<bool>,
    release: watch::Receiver<bool>,
}

static ARMED: Mutex<Vec<Pending>> = Mutex::new(Vec::new());
static NEXT: AtomicU64 = AtomicU64::new(0);

/// The next step named by a key held, until this is released or dropped.
pub(crate) struct Hold {
    reached: watch::Receiver<bool>,
    release: watch::Sender<bool>,
    id: u64,
}

impl Hold {
    /// Answer once a step is held here.
    pub(crate) async fn reached(&mut self) {
        drop(self.reached.wait_for(|reached| *reached).await);
    }

    /// Whether a step was held here.
    pub(crate) fn caught(&self) -> bool {
        *self.reached.borrow()
    }

    /// Let the held step, or the next one, go on.
    pub(crate) fn release(&self) {
        self.release.send_replace(true);
    }
}

impl Drop for Hold {
    fn drop(&mut self) {
        ARMED
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .retain(|armed| armed.id != self.id);
        self.release.send_replace(true);
    }
}

/// A step a hold caught: it waits in [`Self::wait`] until the hold lets it go.
pub(crate) struct Armed(Pending);

impl Armed {
    /// Say the step is held, and wait until it is let go.
    pub(crate) async fn wait(mut self) {
        self.0.reached.send_replace(true);
        drop(self.0.release.wait_for(|released| *released).await);
    }
}

/// Hold the next step `key` names.
pub(crate) fn hold(key: String) -> Hold {
    let (reached, reached_rx) = watch::channel(false);
    let (release, release_rx) = watch::channel(false);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    ARMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(Pending {
            id,
            key,
            reached,
            release: release_rx,
        });
    Hold {
        reached: reached_rx,
        release,
        id,
    }
}

/// The hold armed for the step `key` names, taken off what is armed.
pub(crate) fn armed(key: &str) -> Option<Armed> {
    let mut armed = ARMED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let at = armed.iter().position(|held| held.key == key)?;
    Some(Armed(armed.remove(at)))
}

/// Where the step `key` names passes: one armed waits here until it is let go.
pub(crate) async fn passed(key: &str) {
    if let Some(armed) = armed(key) {
        armed.wait().await;
    }
}

fn canonical(workspace: &str) -> String {
    tilo_server_protocol::WorkspaceId::parse(workspace)
        .map_or_else(|| workspace.to_owned(), |id| id.to_string())
}

/// The key of a write of `record` in `workspace` by the device `device`, before it is kept.
pub(crate) fn write(device: &[u8; 32], workspace: &str, record: &str) -> String {
    format!(
        "write {} {} {record}",
        hex::encode(device),
        canonical(workspace)
    )
}

/// The key of a join of `workspace` on the device `device`, before it dials.
pub(crate) fn join(device: &[u8; 32], workspace: &str) -> String {
    format!("join {} {}", hex::encode(device), canonical(workspace))
}
