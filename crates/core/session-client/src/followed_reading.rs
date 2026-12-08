//! A resource the device's daemon publishes of its own, followed as a reading: each answer waits
//! for the next change, and what a follower shows is the last reading.

#![cfg(unix)]

use std::sync::{Arc, Mutex};

use tilo_actions::remote::ResourceReadRequest;
use tilo_lock::MutexRecover as _;

use crate::daemon_documents::DaemonShell;

/// How long a follow waits before it asks a daemon that did not answer again.
pub const ASK_AGAIN: std::time::Duration = std::time::Duration::from_secs(1);

/// Whether `answer` carried the resource itself: a document, or the reading a provider publishes.
/// An answer that carried nothing of it — one the workspace holds none of, or one still arriving —
/// has no revision the workspace's wait can be made against.
pub fn carried(answer: &serde_json::Value) -> bool {
    answer["records"]
        .get(0)
        .is_some_and(|record| record.get("document").is_some() || record.get("value").is_some())
}

/// A resource the device's daemon publishes of its own, as a reading of `T` (where this
/// computer's folders stand): followed through the device's one read, each answer waiting for the
/// next change. The session keeps no copy of its own: what it shows is the last reading. Cloning shares it; the follow stops once the last clone goes.
pub struct FollowedReading<T> {
    shared: Arc<ReadingShared<T>>,
}

impl<T> Clone for FollowedReading<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

struct ReadingShared<T> {
    /// How many readings moved it, and the last one.
    latest: Arc<Mutex<(u64, T)>>,
    follow: tokio::task::AbortHandle,
}

impl<T> Drop for ReadingShared<T> {
    fn drop(&mut self) {
        self.follow.abort();
    }
}

impl<T> FollowedReading<T>
where
    T: serde::de::DeserializeOwned + Default + Clone + Send + 'static,
{
    /// Follow the daemon's own resource `app` of `workspace` from now on, calling `wake` each
    /// time it moved.
    pub fn follow(
        daemon: &DaemonShell,
        (workspace, app): (&str, &'static str),
        wake: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        let latest = Arc::new(Mutex::new((0_u64, T::default())));
        let follow = {
            let (daemon, latest) = (daemon.clone(), Arc::clone(&latest));
            let workspace = workspace.to_owned();
            daemon.runtime().clone().spawn(async move {
                let mut after = None;
                // Whether a reading was taken yet: the first one moves it whatever its revision.
                let mut taken = false;
                loop {
                    match daemon
                        .read(reading_of(&workspace, app, after.clone()))
                        .await
                    {
                        Ok(readings) => {
                            let told = readings
                                .get("revision")
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned);
                            // Nothing of the resource was here, so there is no revision of it to
                            // wait past: asking again at once asks a daemon that holds nothing on
                            // every round trip.
                            let idle = !carried(&readings) || told == after;
                            // A wait that ended with the revision it was made past brings nothing
                            // new: the reading has not moved, and its followers are not told so.
                            let moved = !taken || told != after;
                            after = told;
                            if moved && let Some(now) = reading_value::<T>(&readings) {
                                taken = true;
                                let mut latest = latest.lock_recover();
                                latest.0 = latest.0.wrapping_add(1);
                                latest.1 = now;
                                drop(latest);
                                wake();
                            }
                            if idle {
                                tokio::time::sleep(ASK_AGAIN).await;
                            }
                        }
                        Err(error) => {
                            tilo_failure::ignored!(
                                "a follow asks again a moment later",
                                tracing::debug!(%error, app, "a followed reading did not read")
                            );
                            tokio::time::sleep(ASK_AGAIN).await;
                        }
                    }
                }
            })
        };
        Self {
            shared: Arc::new(ReadingShared {
                latest,
                follow: follow.abort_handle(),
            }),
        }
    }

    /// A number that moves each time the reading does.
    pub fn revision(&self) -> u64 {
        self.shared.latest.lock_recover().0
    }

    /// The last reading; `T`'s default before the first.
    pub fn get(&self) -> T {
        self.shared.latest.lock_recover().1.clone()
    }
}

/// A read of the daemon's own resource `app` of `workspace`, once it moved past `after`.
fn reading_of(workspace: &str, app: &str, after: Option<String>) -> ResourceReadRequest {
    ResourceReadRequest {
        workspace: workspace.to_owned(),
        app: app.to_owned(),
        record: String::new(),
        joined: false,
        wait_ms: after
            .is_some()
            .then_some(tilo_actions::remote::MAX_REMOTE_WAIT_MS),
        after,
        answer: tilo_actions::remote::ReadAnswer::Reading,
    }
}

/// The reading `readings` answers, as `T`: its default for a resource nothing published, and
/// `None` while it is on its way or does not read.
fn reading_value<T: serde::de::DeserializeOwned + Default>(
    readings: &serde_json::Value,
) -> Option<T> {
    let record = readings["records"].get(0)?;
    if record["absent"].as_bool() == Some(true) {
        return Some(T::default());
    }
    match serde_json::from_value(record.get("value")?.clone()) {
        Ok(value) => Some(value),
        Err(error) => {
            tracing::warn!(%error, "a followed reading does not read");
            None
        }
    }
}
