//! An initial analysis has one opportunity per input version. A sent request
//! may have cost money even if this process never received an answer.
use super::{
    DeviceContextStatus, DeviceContextStore, DeviceContextWrite, DeviceSummary, ERR_META_TOO_LARGE,
    ERR_STALE_ANALYSIS, MAX_META_STORE_BYTES, PendingDeviceDistillation, PersonServices,
    ReviewEligibility,
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Attempt {
    pub workspace: Option<String>,
    pub id: String,
    pub state: State,
    /// This input predates dispatch tracking. Keep it out of every other review,
    /// even after proving its scope and while an explicit retry is in flight.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// Exact active state operation of the primary at recovery or regrant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibility: Option<ReviewEligibility>,
    /// A later upload may add an unrelated section to a reviewed device.
    /// Only an exact reconstruction of the earlier input can serve its timer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<(String, Vec<super::ContextSource>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum State {
    /// Published by this host together with a new input, before any dispatch.
    Fresh,
    Requested,
    Sent,
    Paused,
}

impl Attempt {
    pub(super) fn authorized(&self, current: Option<&ReviewEligibility>) -> bool {
        current.is_some() && self.eligibility.as_ref() == current
    }

    pub(super) fn new(workspace: Option<&str>) -> Self {
        Self {
            workspace: workspace.map(str::to_owned),
            id: uuid::Uuid::new_v4().to_string(),
            state: State::Sent,
            legacy: false,
            eligibility: None,
            reviewed: None,
        }
    }
}

impl DeviceContextStore {
    pub(super) fn attempt(&self, device: &DeviceSummary) -> Option<&Attempt> {
        self.upload_attempts.get(&self.input_version(device))
    }

    pub(super) fn isolated(&self, device: &DeviceSummary) -> bool {
        device.distillation_pending && self.attempt(device).is_none_or(|a| a.legacy)
    }

    pub(super) fn dispatchable(&self, device: &DeviceSummary, workspace: Option<&str>) -> bool {
        device.distillation_pending
            && self.attempt(device).is_some_and(|a| {
                (a.state == State::Fresh
                    && (workspace.is_none()
                        || a.workspace.is_none()
                        || workspace == a.workspace.as_deref()))
                    || (a.state == State::Requested
                        && workspace.is_some()
                        && workspace == a.workspace.as_deref())
            })
    }

    // An unrelated unresolved input must neither hide an owner's offer nor
    // prevent the next genuinely new input from being processed.
    fn pending_upload(&self, owner: Option<&str>) -> Option<&DeviceSummary> {
        self.devices
            .values()
            .filter(|d| d.distillation_pending)
            .max_by_key(|d| {
                let attempt = self.attempt(d);
                (
                    attempt.is_some_and(|a| a.state == State::Requested),
                    attempt.is_some_and(|a| a.state == State::Fresh),
                    attempt.is_some_and(|a| {
                        a.state == State::Sent && owner.is_some() && owner == a.workspace.as_deref()
                    }),
                    d.updated_at_ms,
                )
            })
    }

    fn proves_scope(
        &self,
        services: &PersonServices,
        person: &[u8; 32],
        workspace: &str,
        device: &DeviceSummary,
    ) -> Result<bool, String> {
        let id = &device.device_id;
        let Some(receipt) = self
            .receipts
            .get(id)
            .filter(|_| self.slots.contains_key(id))
        else {
            return Ok(false);
        };
        receipt.proves_full_transfer(workspace, device, || {
            services.committed_sections(person, self, id)
        })
    }

    /// A generation change retires all offers. A later receipt, including
    /// one for identical bytes, cannot establish a missing original scope.
    pub(super) fn carry_uploads(
        &mut self,
        old: &Self,
        workspace: Option<&str>,
        inherited: Option<&str>,
    ) {
        let changed = self.generation != old.generation;
        if changed {
            self.upload_attempts.clear();
        }
        for device in self.devices.values().filter(|d| d.distillation_pending) {
            let id = &device.device_id;
            let prior = old.devices.get(id);
            let same = prior.is_some_and(|d| d.content_hash == device.content_hash);
            let replaced = old.receipts.get(id) != self.receipts.get(id);
            let mut next = Attempt::new(workspace);
            if let Some(d) = prior.filter(|d| old.isolated(d) && same && !replaced) {
                // Recheck the complete receipt under current consent before
                // offering a replacement after another device changes.
                if !changed {
                    continue;
                }
                let Some(a) = old.attempt(d).filter(|a| a.state == State::Paused) else {
                    continue;
                };
                next = a.clone();
            } else if inherited == Some(id) || prior.is_some_and(|d| old.isolated(d) && same) {
                next.workspace = None;
                next.legacy = true;
                next.state = State::Paused;
            } else if !changed {
                continue;
            } else if let Some(d) = prior.filter(|d| {
                same || !super::withdrawn_sources(
                    d,
                    &device.present_sources,
                    &device.enabled_sources,
                )
                .is_empty()
            }) {
                if let Some(a) = old
                    .attempt(d)
                    .filter(|a| d.distillation_pending && !a.legacy)
                {
                    next.workspace.clone_from(&a.workspace);
                    next.eligibility.clone_from(&a.eligibility);
                    next.state = match a.state {
                        State::Requested => State::Sent,
                        other => other,
                    };
                } else {
                    // Withdrawal alone never authorizes a new initial pass.
                    next.workspace = None;
                    next.legacy = true;
                    next.state = State::Paused;
                }
            } else {
                next.state = State::Fresh;
                if let Some(previous) = prior
                    && !previous.distillation_pending
                    && previous.content_hash == previous.distilled_hash
                    && old
                        .attempt(previous)
                        .is_some_and(|a| a.workspace.as_deref() == workspace)
                    && previous
                        .present_sources
                        .iter()
                        .all(|s| device.enabled_sources.contains(s))
                {
                    next.reviewed = Some((
                        previous.content_hash.clone(),
                        previous.present_sources.clone(),
                    ));
                }
            }
            self.upload_attempts
                .insert(self.input_version(device), next);
        }
    }

    pub(super) fn current(&self, pending: &PendingDeviceDistillation) -> bool {
        self.has_version(&pending.device_id, &pending.record_hash)
            // Tasks can reopen a verified source for a deferred question.
            // It owns no upload worker, and must still match the revision.
            && (pending.is_live_reconcile
                || pending.dispatch.is_none()
                || self
                    .upload_attempts
                    .get(&pending.record_hash)
                    .is_some_and(|a| pending.dispatch.as_ref().is_some_and(|d| d.owns(a))))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum ConsentChange {
    Grant(bool),
    Recover,
    Invalidate,
}

impl PersonServices {
    /// A context retry and the assistant acting on it require the same current membership.
    pub async fn owns_private_workspace(&self, person: &[u8; 32], workspace: &str) -> bool {
        if !self.owns_for_person(person, workspace) {
            return false;
        }
        let Ok((_, people)) = self.membership(workspace).await else {
            return false;
        };
        let person = hex::encode(person);
        people
            .get(&person)
            .is_some_and(|mark| !mark.removed && !mark.banned && mark.role == "owner")
            && people
                .iter()
                .all(|(who, mark)| *who == person || mark.removed)
    }

    pub(super) fn context_status(
        &self,
        person: &[u8; 32],
        state: &DeviceContextStore,
        viewer: Option<(&str, Option<&ReviewEligibility>)>,
    ) -> DeviceContextStatus {
        let owner = viewer.map(|(workspace, _)| workspace);
        let mut status = state.status();
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        // A sent, unfinished attempt with no live worker is an unknown
        // outcome. Only signed status can disclose the current retry ID.
        if let Some(device) = state.pending_upload(owner)
            && matches!(
                status.distillation_stage.as_deref(),
                None | Some("ready" | "failed")
            )
        {
            status.briefing_ready = false;
            let Some(a) = state
                .attempt(device)
                .filter(|a| !a.legacy || a.workspace.is_some())
            else {
                status.distillation_stage = Some("failed".into());
                status.distillation_detail = Some(
                    "Analysis is on hold. The original private workspace has not been verified."
                        .into(),
                );
                return status;
            };
            if a.state == State::Fresh {
                return status;
            }
            if a.state == State::Paused {
                status.distillation_stage = Some("failed".into());
                status.distillation_detail = Some("Analysis stopped.".into());
            } else if owner.is_some()
                && owner == a.workspace.as_deref()
                && !a.authorized(viewer.and_then(|(_, stamp)| stamp))
            {
                status.distillation_stage = Some("failed".into());
                status.distillation_detail =
                    Some("Analysis is on hold until your current assistant and permissions are verified.".into());
            } else if a.state == State::Requested
                && status.distillation_stage.as_deref() != Some("failed")
            {
                status.distillation_stage = Some("queued".into());
                status.distillation_detail = None;
            } else {
                if status.distillation_stage.as_deref() != Some("failed") {
                    status.distillation_stage = Some("failed".into());
                    status.distillation_detail =
                        Some("Analysis didn't finish. Trying again may cost more.".into());
                }
                if a.state == State::Sent && owner.is_some() && owner == a.workspace.as_deref() {
                    status.retry_id = Some(a.id.clone());
                }
            }
        }
        status
    }

    /// Withdrawing permission also retires any outstanding retry for this
    /// workspace, including one the owner queued just before opting out.
    pub async fn set_context_retry_enabled(
        &self,
        person: &[u8; 32],
        workspace: &str,
        enabled: bool,
    ) -> Result<(), String> {
        self.update_retries(person, workspace, ConsentChange::Grant(enabled))
            .await
    }

    pub fn bind_review_consent(&self, consent: std::sync::Arc<dyn super::ReviewConsent>) {
        use tilo_lock::MutexRecover as _;
        *self
            .inner
            .device_context_runtime
            .review_consent
            .lock_recover() = Some(std::sync::Arc::downgrade(&consent));
    }

    pub(super) async fn current_review_consent(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Option<ReviewEligibility> {
        use tilo_lock::MutexRecover as _;
        let service = self
            .inner
            .device_context_runtime
            .review_consent
            .lock_recover()
            .as_ref()
            .and_then(std::sync::Weak::upgrade);
        service?.current(workspace, person).await
    }

    /// Eligibility is read-only. A missing or changed version cannot authorize
    /// an old click, even if nobody observed the pause.
    pub(super) async fn recovered_revision(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> Option<ReviewEligibility> {
        let workspace = workspace?;
        let state = self.load_device_context_store(person).ok()?;
        let device = state.pending_upload(Some(workspace))?;
        let a = state.attempt(device)?;
        if a.workspace.as_deref() != Some(workspace) || a.state == State::Paused {
            return None;
        }
        self.current_review_consent(person, workspace).await
    }

    pub async fn invalidate_recovered_retries(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Result<(), String> {
        self.update_retries(person, workspace, ConsentChange::Invalidate)
            .await
    }

    pub fn needs_upload_scope(&self, person: &[u8; 32], workspace: &str) -> bool {
        self.load_device_context_store(person).is_ok_and(|s| {
            s.devices.values().any(|d| {
                d.distillation_pending
                    && s.attempt(d).map_or_else(
                        || s.receipts.contains_key(&d.device_id),
                        |a| {
                            a.state == State::Sent
                                && a.workspace.as_deref() == Some(workspace)
                                && a.eligibility.is_some()
                        },
                    )
            })
        })
    }

    /// Bind a proven input or replace an obsolete offer after a resume.
    /// This cannot resume an opt-out, grant permission, or request a dispatch.
    pub async fn recover_upload_scope(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Result<(), String> {
        self.update_retries(person, workspace, ConsentChange::Recover)
            .await
    }

    async fn update_retries(
        &self,
        person: &[u8; 32],
        workspace: &str,
        change: ConsentChange,
    ) -> Result<(), String> {
        let enabled = matches!(change, ConsentChange::Grant(true) | ConsentChange::Recover);
        let eligibility = if enabled {
            self.current_review_consent(person, workspace).await
        } else {
            None
        };
        let _write = DeviceContextWrite::acquire(person).await;
        let (changed, _, _) = self.inner.device_context.mutate_strict(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                let mut changed = false;
                for device in state.devices.values().filter(|d| d.distillation_pending) {
                    let revision = state.input_version(device);
                    let previous = state.upload_attempts.get(&revision);
                    let legacy = if let Some(a) = previous {
                        if a.workspace.as_deref() != Some(workspace) {
                            continue;
                        }
                        let paused = a.state == State::Paused;
                        let replace = match change {
                            ConsentChange::Recover => {
                                a.state == State::Sent
                                    && a.eligibility
                                        .as_ref()
                                        .zip(eligibility.as_ref())
                                        .is_some_and(|(old, now)| {
                                            old.grant == now.grant && old.state != now.state
                                        })
                            }
                            ConsentChange::Grant(true) => {
                                paused
                                    || (a.state == State::Sent
                                        && !a.authorized(eligibility.as_ref()))
                            }
                            ConsentChange::Grant(false) => !paused,
                            ConsentChange::Invalidate => !paused && a.state != State::Fresh,
                        };
                        if !replace {
                            continue;
                        }
                        a.legacy
                    } else {
                        if !enabled {
                            continue;
                        }
                        true
                    };
                    let mut next = Attempt::new(Some(workspace));
                    next.legacy = legacy;
                    if enabled {
                        if eligibility.is_none()
                            || (legacy && !state.proves_scope(self, person, workspace, device)?)
                        {
                            continue;
                        }
                        next.eligibility.clone_from(&eligibility);
                    }
                    if !enabled {
                        next.state = State::Paused;
                    }
                    state.upload_attempts.insert(revision, next);
                    changed = true;
                }
                Ok((changed, changed))
            },
        )?;
        if changed {
            self.set_device_distillation_progress(
                person,
                Some("failed"),
                Some(if enabled {
                    "Analysis didn't finish. Trying again may cost more."
                } else {
                    "Analysis stopped."
                }),
                false,
            );
        }
        Ok(())
    }

    pub(super) async fn retry_upload(
        &self,
        person: &[u8; 32],
        workspace: &str,
        id: &str,
    ) -> Result<DeviceContextStatus, String> {
        let eligibility = self.recovered_revision(person, Some(workspace)).await;
        let _write = DeviceContextWrite::acquire(person).await;
        let ((), state, _) = self.inner.device_context.mutate_strict(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                let status =
                    self.context_status(person, state, Some((workspace, eligibility.as_ref())));
                if status.retry_id.as_deref() != Some(id) {
                    return Err("That analysis is no longer waiting for a retry.".into());
                }
                let device = state
                    .pending_upload(Some(workspace))
                    .ok_or(ERR_STALE_ANALYSIS)?;
                let mut next = Attempt::new(Some(workspace));
                next.legacy = state.attempt(device).is_some_and(|a| a.legacy);
                if next.legacy {
                    if !state.proves_scope(self, person, workspace, device)? {
                        return Err(ERR_STALE_ANALYSIS.to_owned());
                    }
                }
                next.eligibility = eligibility;
                next.state = State::Requested;
                state
                    .upload_attempts
                    .insert(state.input_version(device), next);
                Ok(((), true))
            },
        )?;
        self.set_device_distillation_progress(
            person,
            Some("queued"),
            Some("Preparing to retry analysis…"),
            false,
        );
        Ok(self.context_status(person, &state, None))
    }
}
