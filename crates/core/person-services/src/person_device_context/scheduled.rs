//! An upload or timed review gets one dispatch for this source and obligation. A
//! provider accepting the request says nothing about completing the work.

#[cfg(feature = "test-support")]
mod interleaving;

use std::sync::{Arc, Mutex};
use tilo_lock::MutexRecover as _;

use super::initial::{Attempt, State};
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
    claim: Claim,
    profile: Option<bool>,
    first_profile: Option<[u8; 32]>,
    started: Mutex<bool>,
    #[cfg(feature = "test-support")]
    interleave: std::sync::OnceLock<interleaving::Interleaving>,
}

pub(super) enum Claim {
    Scheduled(String),
    Upload(Box<Attempt>),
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
        claim: Claim,
        profile: Option<bool>,
        first_profile: Option<[u8; 32]>,
    ) -> Self {
        Self(Arc::new(Dispatch {
            person: *person,
            workspace: workspace.map(str::to_owned),
            device: device.to_owned(),
            revision: revision.to_owned(),
            claim,
            profile,
            first_profile,
            started: Mutex::new(false),
            #[cfg(feature = "test-support")]
            interleave: std::sync::OnceLock::new(),
        }))
    }

    /// An ordinary upload carries its own profile choice across retries.
    /// Scheduled and legacy work keep their existing routing.
    #[must_use]
    pub fn profile_review(&self) -> Option<bool> {
        self.0.profile
    }

    /// Onboarding UI and input size cannot turn this retry into a profile.
    #[must_use]
    pub fn update_only(&self) -> bool {
        matches!(&self.0.claim, Claim::Upload(a) if a.state.update_revision().is_some())
    }

    /// The answerer must carry this exact reviewed selection through resolve.
    pub async fn matches_update_route(&self, services: &PersonServices, route: &str) -> bool {
        let dispatch = &self.0;
        let (Claim::Upload(attempt), Some(workspace)) = (&dispatch.claim, &dispatch.workspace)
        else {
            return false;
        };
        attempt
            .current_update(services, &dispatch.person, workspace)
            .await
            .is_some_and(|approved| approved.route == route)
    }

    /// Only the worker which handed off this first profile can attest to
    /// its terminal answer. A lost response leaves the original Sent intact.
    pub async fn failed_profile(&self, services: &PersonServices) -> Result<(), String> {
        let dispatch = &self.0;
        let Some(proof) = dispatch.first_profile else {
            return Ok(());
        };
        if !self.started()
            || dispatch.profile != Some(true)
            || !matches!(&dispatch.claim, Claim::Upload(a) if a.state == State::Fresh)
        {
            return Ok(());
        }
        let person = &dispatch.person;
        let lock = person_sections_lock(person);
        let _guard = lock.lock().await;
        services.inner.device_context.mutate_strict_quiet(
            person,
            &services.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                if services.stopped()
                    || !state.has_version(&dispatch.device, &dispatch.revision)
                    || state.publication.analysis_once.is_some()
                {
                    return Ok(((), false));
                }
                let Some(attempt) = state.upload_attempts.get_mut(&dispatch.revision) else {
                    return Ok(((), false));
                };
                if self.owns(attempt)
                    && attempt.state == State::Sent
                    && attempt.profile
                    && attempt.eligibility.is_none()
                {
                    attempt.state = State::FailedProfile(proof);
                    return Ok(((), true));
                }
                Ok(((), false))
            },
        )?;
        Ok(())
    }

    pub(crate) fn scheduled(&self) -> bool {
        matches!(self.0.claim, Claim::Scheduled(_))
    }

    fn started(&self) -> bool {
        #[cfg(feature = "test-support")]
        if let Some(gate) = self.0.interleave.get() {
            gate.reading(&self.0.started);
        }
        *self.0.started.lock_recover()
    }

    pub(super) fn owns(&self, attempt: &Attempt) -> bool {
        matches!(&self.0.claim, Claim::Upload(a)
            if a.id == attempt.id && a.workspace == attempt.workspace
                && (a.state == attempt.state || self.started()))
    }

    /// Recheck the retry's original scope both before provider handoff
    /// and after waiting for a result, before it can reach local work.
    pub async fn retry_authorized(&self, services: &PersonServices) -> bool {
        let dispatch = &self.0;
        if let Claim::Upload(a) = &dispatch.claim
            && a.state.requested()
        {
            let Some(scope) = dispatch.workspace.as_deref() else {
                return false;
            };
            if self.update_only() {
                return a
                    .current_update(services, &dispatch.person, scope)
                    .await
                    .is_some();
            }
            if !a.authorized(
                services
                    .current_review_consent(&dispatch.person, scope)
                    .await
                    .as_ref(),
            ) {
                return false;
            }
            return services
                .owns_private_workspace(&dispatch.person, scope)
                .await;
        }
        true
    }

    fn claim_is_current(&self, state: &DeviceContextStore) -> bool {
        let dispatch = &self.0;
        state.has_version(&dispatch.device, &dispatch.revision)
            && match &dispatch.claim {
                Claim::Scheduled(key) => state.review_attempts.contains_key(key),
                Claim::Upload(_) => {
                    state
                        .upload_attempts
                        .get(&dispatch.revision)
                        .is_some_and(|a| self.owns(a))
                        && state
                            .devices
                            .get(&dispatch.device)
                            .is_some_and(|d| d.distillation_pending)
                }
            }
    }

    pub(crate) async fn start(
        &self,
        services: &PersonServices,
        workspace: Option<&str>,
        deadline: tilo_clock::time::Instant,
    ) -> Result<bool, String> {
        let dispatch = &self.0;
        if dispatch.workspace.as_deref() != workspace
            || (!self.update_only() && !self.retry_authorized(services).await)
        {
            return Ok(false);
        }
        let person = &dispatch.person;
        // Capture authority before the first provider handoff. Status reads
        // cannot mint authority after a pause or a replacement assistant.
        let initial_grant = match (&dispatch.claim, workspace) {
            (Claim::Upload(a), Some(scope)) if a.state == State::Fresh => {
                services.current_review_consent(person, scope).await
            }
            _ => None,
        };
        let guard = super::DeviceContextWrite::acquire(person).await;
        if self.update_only() {
            // Validate the queued scope after waiting for the source writer.
            // A cancellation here must not leave the old choice dispatchable.
            let state = services.review_queue(&guard, workspace).await?;
            if !state
                .upload_attempts
                .get(&dispatch.revision)
                .is_some_and(|a| self.owns(a))
            {
                return Ok(false);
            }
        }
        if services.stopped() || tilo_clock::now() >= deadline {
            return Ok(false);
        }
        // Serialize all stages with sync and withdrawal. Only the claim is
        // shared. Permission to use an earlier source is never cached.
        if self.started() {
            if self.update_only() {
                return Ok(false);
            }
            let state = services.load_device_context_store(person)?;
            return Ok(self.claim_is_current(&state));
        }
        #[cfg(feature = "test-support")]
        let watch = dispatch
            .interleave
            .get()
            .map(|_| services.device_context_changes());
        // A classifier can read Sent straight from disk without taking the
        // person lock. Make its ownership check wait for this write's result.
        // Another worker, even for the same attempt, has a different lock.
        let mut started = dispatch.started.lock_recover();
        let (first, _, changed) = services.inner.device_context.mutate_strict_quiet(
            person,
            &services.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                if !state.has_version(&dispatch.device, &dispatch.revision) {
                    return Ok((false, false));
                }
                match &dispatch.claim {
                    Claim::Upload(upload) => {
                        let upload = upload.as_ref();
                        // A missing attempt is an ambiguous legacy upload.
                        // Both a fresh dispatch and a retry require positive proof.
                        if upload.state != State::Fresh && !upload.state.requested() {
                            return Ok((false, false));
                        }
                        if !state
                            .devices
                            .get(&dispatch.device)
                            .is_some_and(|d| d.distillation_pending)
                            || state.upload_attempts.get(&dispatch.revision) != Some(upload)
                        {
                            return Ok((false, false));
                        }
                        let mut sent = upload.clone();
                        if sent.state == State::Fresh {
                            sent.profile_sender = None;
                            sent.eligibility.clone_from(&initial_grant);
                            sent.profile = dispatch.profile == Some(true);
                        }
                        sent.state = upload.state.dispatched();
                        state
                            .upload_attempts
                            .insert(dispatch.revision.clone(), sent);
                    }
                    Claim::Scheduled(key) => {
                        if state.review_attempts.contains_key(key) {
                            return Ok((false, false));
                        }
                        state
                            .review_attempts
                            .insert(key.clone(), DeviceContextRuntime::now_ms());
                    }
                }
                Ok((true, true))
            },
        )?;
        #[cfg(feature = "test-support")]
        if let (Some(gate), Some(watch)) = (dispatch.interleave.get(), watch) {
            gate.committed(matches!(watch.has_changed(), Ok(false)));
        }
        *started = first;
        drop(started);
        if changed {
            services.inner.device_context.notify();
        }
        drop(guard);
        Ok(first)
    }
}
