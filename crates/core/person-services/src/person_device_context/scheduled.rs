//! A timed review gets one dispatch for this source and obligation. A
//! provider accepting the request says nothing about completing the work.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde_json::json;

use super::{
    DeviceContextRuntime, DeviceContextStore, DeviceSummary, ERR_META_TOO_LARGE,
    MAX_META_STORE_BYTES, OpenLoopItem, PersonServices, person_sections_lock,
};

/// A question the assistant rechecked against Tasks and the changed input.
#[derive(Clone, Debug)]
pub struct ScheduledQuestion {
    pub key: String,
    pub source: String,
    pub since_ms: i64,
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Wake {
    pub at: i64,
    // A promise may run between ordinary hourly checks.
    pub hourly: bool,
    pub key: String,
}

impl Wake {
    /// The dispatch identity deliberately excludes the time the scheduler
    /// happened to notice the work. A later tick cannot mint another try.
    fn new(at: i64, hourly: bool, identity: &serde_json::Value) -> Self {
        Self {
            at,
            hourly,
            key: blake3::hash(identity.to_string().as_bytes())
                .to_hex()
                .to_string(),
        }
    }
}

impl DeviceContextStore {
    pub(super) fn next_reviews(
        &self,
        active: &[OpenLoopItem],
        chosen: &DeviceSummary,
        workspace: Option<&str>,
        interval_ms: i64,
        questions: &[ScheduledQuestion],
    ) -> Vec<Wake> {
        let revision = self.input_version(chosen);
        let promises = active.iter().filter_map(|item| {
            let at = item.review_at_ms?;
            if at <= chosen.distilled_at_ms
                || item.provenance != "source-verified"
                || item
                    .linked_task
                    .as_ref()
                    .is_some_and(|link| Some(link.workspace.as_str()) != workspace)
            {
                return None;
            }
            Some(Wake::new(
                at,
                false,
                &json!([
                    "promise",
                    item.linked_task.as_ref().map(|link| &link.workspace),
                    revision,
                    item.id,
                    item.opened_at_ms,
                    at
                ]),
            ))
        });
        let corrections = questions.iter().filter_map(|q| {
            if !self
                .devices
                .values()
                .any(|device| self.has_version(&device.device_id, &q.source))
            {
                return None;
            }
            let at = q
                .since_ms
                .max(chosen.distilled_at_ms)
                .saturating_add(interval_ms);
            Some(Wake::new(
                at,
                true,
                &json!(["question", workspace, q.source, q.key]),
            ))
        });
        let mut pending: Vec<_> = promises
            .chain(corrections)
            .filter(|wake| !self.review_attempts.contains_key(&wake.key))
            .collect();
        pending.sort_unstable();
        pending
    }
}

/// One analysis can make parallel classifier and review calls. They share
/// this handle. A separate analysis must acquire its own durable claim.
#[derive(Clone)]
pub struct ReviewDispatch(Arc<Dispatch>);

struct Dispatch {
    person: [u8; 32],
    workspace: Option<String>,
    device: String,
    revision: String,
    key: String,
    started: AtomicBool,
}

impl std::fmt::Debug for ReviewDispatch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReviewDispatch").finish_non_exhaustive()
    }
}

impl ReviewDispatch {
    pub(super) fn new(
        person: &[u8; 32],
        workspace: Option<&str>,
        device: &str,
        revision: &str,
        wake: &Wake,
    ) -> Self {
        Self(Arc::new(Dispatch {
            person: *person,
            workspace: workspace.map(str::to_owned),
            device: device.to_owned(),
            revision: revision.to_owned(),
            key: wake.key.clone(),
            started: AtomicBool::new(false),
        }))
    }

    pub(crate) async fn start(
        &self,
        services: &PersonServices,
        workspace: Option<&str>,
    ) -> Result<bool, String> {
        let dispatch = &self.0;
        if dispatch.workspace.as_deref() != workspace {
            return Ok(false);
        }
        let person = &dispatch.person;
        let lock = person_sections_lock(person);
        let _guard = lock.lock().await;
        // Serialize all stages with sync and withdrawal. Only the claim is
        // shared. Permission to use an earlier source is never cached.
        if dispatch.started.load(Ordering::Relaxed) {
            let state = services.load_device_context_store(person)?;
            return Ok(state.has_version(&dispatch.device, &dispatch.revision)
                && state.review_attempts.contains_key(&dispatch.key));
        }
        let (first, _, _) = services.inner.device_context.mutate_strict(
            person,
            &services.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                if !state.has_version(&dispatch.device, &dispatch.revision)
                    || state.review_attempts.contains_key(&dispatch.key)
                {
                    return Ok((false, false));
                }
                state
                    .review_attempts
                    .insert(dispatch.key.clone(), DeviceContextRuntime::now_ms());
                Ok((true, true))
            },
        )?;
        dispatch.started.store(first, Ordering::Relaxed);
        Ok(first)
    }
}
