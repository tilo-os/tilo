//! The notification a mounted window raises when its save gave up while nobody could see it, and
//! that notification's "Try again" coming back.
//!
//! The save status surface decides when (see
//! [`SaveStatusSurface::take_notice`](crate::SaveStatusSurface::take_notice)); this posts it
//! through the host's notifications under a tag of this window's own, and routes the click back
//! to the window that raised it.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, Once};

use tilo_ui_base::lock::MutexRecover as _;

/// The activation URI scheme of framework windows' save notifications.
const SCHEME: &str = "tilo-save";
/// The activation of "Try again", followed by the window's id.
const RETRY: &str = "tilo-save:retry/";

/// Windows waiting for a "Try again", and those it reached.
#[derive(Default)]
struct Retries {
    windows: HashMap<u64, tilo_process_services::wake::WakeHandle>,
    asked: HashSet<u64>,
}

static RETRIES: LazyLock<Mutex<Retries>> = LazyLock::new(Mutex::default);

fn retries() -> MutexGuard<'static, Retries> {
    RETRIES.lock_recover()
}

/// A click on "Try again", from whatever thread the platform reports it.
fn activated(uri: &str) {
    let Some(id) = uri
        .strip_prefix(RETRY)
        .and_then(|id| id.parse::<u64>().ok())
    else {
        return;
    };
    let mut retries = retries();
    if let Some(wake) = retries.windows.get(&id).cloned() {
        retries.asked.insert(id);
        drop(retries);
        wake.wake();
    }
}

/// One window's save notification.
pub(crate) struct SaveNotices {
    id: u64,
    notifier: Option<Arc<dyn tilo_process_services::notify::Notifier>>,
}

impl SaveNotices {
    pub(crate) fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        static HANDLER: Once = Once::new();
        HANDLER
            .call_once(|| tilo_process_services::notify::set_activation_handler(SCHEME, activated));
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        retries()
            .windows
            .insert(id, tilo_process_services::wake::WakeHandle::new());
        Self { id, notifier: None }
    }

    /// The tag this window's notification shows under: one per window, so two notes that both
    /// failed to save each say so.
    fn tag(&self) -> String {
        format!("save-{}", self.id)
    }

    /// The host's notifications, resolved once.
    fn notifier(&mut self) -> Arc<dyn tilo_process_services::notify::Notifier> {
        self.notifier
            .get_or_insert_with(|| tilo_process_services::process::current().notifications)
            .clone()
    }

    /// Raise or take down what `surface` asks at `now` about the document titled `title` in
    /// `app`, and take a "Try again" chosen on the notification. Returns whether the person asked
    /// to try again, so the save is submitted once more.
    pub(crate) fn deliver(
        &mut self,
        surface: &mut crate::SaveStatusSurface,
        title: Option<&str>,
        app: &str,
        now: tilo_process_services::time::Instant,
    ) -> bool {
        let asked = retries().asked.remove(&self.id);
        if asked {
            surface.retry_from_notice();
        }
        if surface.take_withdrawal()
            && let Err(error) = self.notifier().withdraw(&self.tag())
        {
            tracing::debug!(%error, "withdrawing the note's save notification");
        }
        if let Some(notice) = surface.take_notice(now, title, app) {
            let notification = tilo_process_services::notify::Notification::new(
                self.tag(),
                notice.title,
                notice.body,
            )
            .with_activation(format!("{RETRY}{}", self.id))
            .with_action(notice.action)
            .with_severity(tilo_process_services::notify::Severity::Warning);
            if let Err(error) = self.notifier().show(&notification) {
                tracing::warn!(%error, "telling the person a note was not saved");
            }
        }
        asked
    }
}

impl Drop for SaveNotices {
    fn drop(&mut self) {
        let mut retries = retries();
        retries.windows.remove(&self.id);
        retries.asked.remove(&self.id);
    }
}
