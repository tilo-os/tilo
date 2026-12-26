//! An initial analysis has one opportunity per input version. A sent request
//! may have cost money even if this process never received an answer.
mod update;
use update::retire_update;

use super::{
    DeviceContextStatus, DeviceContextStore, DeviceContextWrite, DeviceSummary, ERR_META_TOO_LARGE,
    ERR_STALE_ANALYSIS, MAX_META_STORE_BYTES, PendingDeviceDistillation, PersonServices,
    ReviewEligibility,
    selection::{FullScan, Selection},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Attempt {
    pub workspace: Option<String>,
    pub id: String,
    pub state: State,
    /// This version was selected for a profile even if the upload was small.
    /// It confers no permission and does not hold the intro open.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub profile: bool,
    /// Only the owner who signed every batch of this full scan may select
    /// it after publication. This field retires at the first handoff.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_sender: Option<[u8; 32]>,
    /// This input predates dispatch tracking. Keep it out of every other review,
    /// even after proving its scope and while an explicit retry is in flight.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub legacy: bool,
    /// Withdrawal cannot grant a retry. An unchanged device can retain its
    /// original workspace for graph attribution alone.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    removed_source: bool,
    /// Exact active state operation of the primary at recovery or regrant.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eligibility: Option<ReviewEligibility>,
    /// A later upload may add an unrelated section to a reviewed device.
    /// Only an exact reconstruction of the earlier input can serve its timer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<(String, Vec<super::ContextSource>)>,
    /// Host commit time of unchanged Profile employment. No text or grant.
    /// Absent on the originating version and on older hosts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile_role_observed_ms: Option<i64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum State {
    /// Published by this host together with a new input, before any dispatch.
    Fresh,
    Requested,
    Sent,
    Paused,
    /// The original profile worker received a finished but unusable answer.
    /// Bind it to the original receipt, dispatch and active primary.
    FailedProfile([u8; 32]),
    /// Explicit ordinary retry of an untracked input. Older workers must
    /// not mistake this for permission to start a profile after a restart.
    RequestedUpdate([u8; 32]),
    /// An update crossed the provider boundary. Even a fresh choice on
    /// this version is limited to another single update.
    SentUpdate,
    /// Unlike `RequestedUpdate`, cancelling this queue entry cannot restore
    /// eligibility for a saved profile.
    RepeatUpdate([u8; 32]),
}

impl State {
    pub(super) fn requested(self) -> bool {
        self == Self::Requested || self.update_revision().is_some()
    }

    pub(super) fn dispatched(self) -> Self {
        if self.update_revision().is_some() {
            Self::SentUpdate
        } else {
            Self::Sent
        }
    }

    pub(super) fn sent(self) -> bool {
        matches!(self, Self::Sent | Self::SentUpdate)
    }

    pub(super) fn update_revision(self) -> Option<[u8; 32]> {
        match self {
            Self::RequestedUpdate(key) | Self::RepeatUpdate(key) => Some(key),
            _ => None,
        }
    }
}

impl Attempt {
    fn bind_scan(&mut self, workspace: Option<&str>, scan: Option<Selection>) {
        let scan = scan.filter(|_| self.workspace.as_deref() == workspace);
        self.profile = scan.is_some_and(Selection::selected);
        self.profile_sender = scan.map(|s| s.signer);
    }

    fn replace_receipt(
        &mut self,
        workspace: Option<&str>,
        scan: Option<Selection>,
        replaced: bool,
    ) {
        if self.state == State::Fresh {
            // Retire the earlier worker even when the evidence hash is
            // identical. A later hold must match the new signed receipt.
            self.id = uuid::Uuid::new_v4().to_string();
            self.bind_scan(workspace, scan);
        } else if replaced && matches!(self.state, State::FailedProfile(_)) {
            self.state = State::Sent;
        }
    }

    // An origin tag alone cannot buy another dispatch. Keep the original
    // review depth, never an old approval or proof for a different receipt.
    fn carry_pending(&mut self, previous: &Self, retagged: bool, unchanged: bool) {
        if previous.state == State::Fresh {
            if unchanged {
                // Older hosts could attach a different device's hold. Only
                // carry a selection bound to this signed full transfer.
                self.profile = previous.profile && previous.profile_sender.is_some();
                self.profile_sender = previous.profile_sender;
                self.reviewed.clone_from(&previous.reviewed);
            }
        } else if retagged {
            self.profile = previous.profile;
        }
        self.workspace.clone_from(&previous.workspace);
        self.eligibility.clone_from(&previous.eligibility);
        self.state = match previous.state {
            State::Requested | State::FailedProfile(_) => State::Sent,
            other => other,
        };
    }

    fn carry_isolated(&self) -> Option<Self> {
        let state = match self.state {
            State::Paused => State::Paused,
            State::SentUpdate | State::RepeatUpdate(_) => State::SentUpdate,
            _ => return None,
        };
        Some(Self {
            state,
            ..self.clone()
        })
    }

    pub(super) fn review_workspace(&self) -> Option<&str> {
        self.workspace.as_deref().filter(|_| !self.removed_source)
    }

    pub(super) fn authorized(&self, current: Option<&ReviewEligibility>) -> bool {
        current.is_some() && self.eligibility.as_ref() == current
    }

    pub(super) fn new(workspace: Option<&str>) -> Self {
        Self {
            workspace: workspace.map(str::to_owned),
            id: uuid::Uuid::new_v4().to_string(),
            state: State::Sent,
            profile: false,
            profile_sender: None,
            legacy: false,
            removed_source: false,
            eligibility: None,
            reviewed: None,
            profile_role_observed_ms: None,
        }
    }
}

impl DeviceContextStore {
    pub(super) fn attempt(&self, device: &DeviceSummary) -> Option<&Attempt> {
        self.upload_attempts.get(&self.input_version(device))
    }

    pub(super) fn isolated(&self, device: &DeviceSummary) -> bool {
        self.single_review()
            || self.reviewed_version(device)
            || (device.distillation_pending && self.attempt(device).is_none_or(|a| a.legacy))
    }

    pub(super) fn dispatchable(&self, device: &DeviceSummary, workspace: Option<&str>) -> bool {
        device.distillation_pending
            && !self.reviewed_version(device)
            && self.attempt(device).is_some_and(|a| {
                (a.state == State::Fresh
                    && (workspace.is_none()
                        || a.workspace.is_none()
                        || workspace == a.workspace.as_deref()))
                    || (a.state.requested()
                        && workspace.is_some()
                        && workspace == a.workspace.as_deref())
            })
    }

    fn pending_after_removal(&self) -> bool {
        let mut pending = self
            .devices
            .values()
            .filter(|d| d.distillation_pending)
            .peekable();
        pending.peek().is_some()
            && pending.all(|d| {
                self.attempt(d)
                    .is_some_and(|a| a.removed_source && a.legacy && a.state == State::Paused)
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
                    attempt.is_some_and(|a| a.state.requested()),
                    attempt.is_some_and(|a| a.state == State::Fresh),
                    attempt.is_some_and(|a| {
                        a.state.sent() && owner.is_some() && owner == a.workspace.as_deref()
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
            .filter(|r| !r.whole && self.slots.contains_key(id))
        else {
            return Ok(false);
        };
        receipt.proves_full_transfer(workspace, device, || {
            services.committed_sections(person, self, id)
        })
    }

    /// Another device can advance the generation without changing this
    /// completed input. Only its original ordinary upload proves its scope.
    fn unchanged_review(&self, device: &DeviceSummary) -> Option<&Attempt> {
        let prior = self.devices.get(&device.device_id)?;
        self.attempt(prior).filter(|a| {
            !a.legacy
                && !prior.distillation_pending
                && !self.isolated(prior)
                && !prior.distilled_hash.is_empty()
                && prior.distilled_hash == prior.content_hash
                && prior.content_hash == device.content_hash
                && prior.present_sources == device.present_sources
                && prior.enabled_sources == device.enabled_sources
        })
    }

    pub(super) fn attributable(&self, device: &DeviceSummary, workspace: Option<&str>) -> bool {
        (!self.isolated(device) || (workspace.is_some() && self.independent_review(device)))
            && self.slots.contains_key(&device.device_id)
            && self
                .attempt(device)
                .is_some_and(|a| a.workspace.as_deref() == workspace)
    }

    pub(super) fn independent_review(&self, device: &DeviceSummary) -> bool {
        !self.single_review()
            && !self.reviewed_version(device)
            && self.attempt(device).is_some_and(|a| {
                a.removed_source
                    && a.legacy
                    && a.state == State::Paused
                    && a.reviewed.as_ref().is_some_and(|(hash, sources)| {
                        hash == &device.content_hash && sources == &device.present_sources
                    })
            })
    }

    fn reviewed_input(
        &self,
        prior: Option<&DeviceSummary>,
        device: &DeviceSummary,
        workspace: Option<&str>,
    ) -> Option<(String, Vec<super::ContextSource>)> {
        if let Some(previous) = prior
            && !previous.distillation_pending
            && previous.content_hash == previous.distilled_hash
            && self
                .attempt(previous)
                .is_some_and(|a| a.workspace.as_deref() == workspace)
            && previous
                .present_sources
                .iter()
                .all(|s| device.enabled_sources.contains(s))
        {
            return Some((
                previous.content_hash.clone(),
                previous.present_sources.clone(),
            ));
        }
        None
    }

    /// A generation change retires all offers. A later receipt, including
    /// one for identical bytes, cannot establish a missing original scope.
    pub(super) fn carry_uploads(
        &mut self,
        old: &Self,
        workspace: Option<&str>,
        inherited: Option<&str>,
        retagged: Option<&str>,
        full: Option<FullScan<'_>>,
    ) {
        let changed = self.publication.generation != old.publication.generation;
        if changed {
            self.upload_attempts.clear();
        }
        for device in self.devices.values() {
            if self.reviewed_version(device) {
                continue;
            }
            if !device.distillation_pending {
                if changed && let Some(previous) = old.unchanged_review(device) {
                    self.upload_attempts
                        .insert(self.input_version(device), previous.clone());
                }
                continue;
            }
            let id = &device.device_id;
            let prior = old.devices.get(id);
            let same = prior.is_some_and(|d| d.content_hash == device.content_hash);
            let replaced = old.receipts.get(id) != self.receipts.get(id);
            let unchanged =
                prior == Some(device) && !replaced && self.slots.get(id) == old.slots.get(id);
            // A new signed full transfer may replace a waiting delta
            // without changing a single byte of the merged sections.
            let scan = full
                .filter(|s| s.device == id && replaced && self.receipts.contains_key(id))
                .map(|s| s.selection);
            let mut next = Attempt::new(workspace);
            if let Some(d) = prior.filter(|d| old.isolated(d) && same && !replaced) {
                // Recheck the complete receipt under current consent before
                // offering a replacement after another device changes.
                if !changed {
                    continue;
                }
                let Some(a) = old.attempt(d).and_then(Attempt::carry_isolated) else {
                    continue;
                };
                next = a;
            } else if inherited == Some(id) || prior.is_some_and(|d| old.isolated(d) && same) {
                next.workspace = None;
                next.legacy = true;
                next.state = State::Paused;
                // The upload still includes held data. Do not invent a
                // reason if another unresolved input could be its source.
                next.removed_source = old.pending_after_removal();
            } else if !changed {
                if !unchanged
                    && let Some(a) = self.upload_attempts.get_mut(&self.input_version(device))
                {
                    a.replace_receipt(workspace, scan, replaced);
                }
                continue;
            } else if let Some(d) = prior.filter(|d| {
                same || retagged == Some(id)
                    || !super::withdrawn_sources(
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
                    let same_scan = unchanged && self.receipts.contains_key(id);
                    next.carry_pending(a, retagged == Some(id), same_scan);
                } else {
                    next.removed_source = self.withdrawn_at != old.withdrawn_at
                        && ((!d.distillation_pending
                            && !d.distilled_hash.is_empty()
                            && d.content_hash == d.distilled_hash)
                            || old.attempt(d).is_some_and(|a| a.removed_source));
                    // Clearing another device invalidates a mixed summary. The
                    // exact unchanged input still belongs to its original graph.
                    next.workspace = None;
                    if next.removed_source
                        && let Some(previous) = old.unchanged_review(device)
                    {
                        next.workspace.clone_from(&previous.workspace);
                        next.reviewed = Some((d.content_hash.clone(), d.present_sources.clone()));
                    }
                    // Withdrawal alone never authorizes a new initial pass.
                    next.legacy = true;
                    next.state = State::Paused;
                }
            } else {
                next.state = State::Fresh;
                next.reviewed = old.reviewed_input(prior, device, workspace);
            }
            if next.state == State::Fresh && scan.is_some() {
                next.bind_scan(workspace, scan);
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

impl ConsentChange {
    fn replaces(self, a: &Attempt, eligibility: Option<&ReviewEligibility>) -> bool {
        let paused = a.state == State::Paused;
        match self {
            Self::Recover => {
                a.state == State::Sent
                    && a.eligibility
                        .as_ref()
                        .zip(eligibility)
                        .is_some_and(|(old, now)| old.grant == now.grant && old.state != now.state)
            }
            Self::Grant(true) => {
                paused
                    || matches!(a.state, State::FailedProfile(_))
                    || (a.state == State::Sent && !a.authorized(eligibility))
            }
            Self::Grant(false) => !paused,
            Self::Invalidate => !paused && a.state != State::Fresh,
        }
    }
}

impl PersonServices {
    /// Graph seeds identify a section, but not its device or version. Only
    /// sections disjoint from every withdrawal and hold are attributable.
    /// Unreadable metadata cannot establish that any import is independent.
    pub(crate) fn graph_sources(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> (
        Option<Vec<super::ContextSource>>,
        Option<super::ProfileDecisions>,
    ) {
        let Ok(state) = self.load_device_context_store(person) else {
            return (Some(Vec::new()), None);
        };
        let decisions = self.profile_decisions(person, &state, workspace);
        let mut blocked = state.publication.isolated_seeds.clone();
        // Ordinary clears commit these watermarks too, even when the last
        // device is gone. A later scan can reuse the very same source keys.
        blocked.extend(state.withdrawn_at.keys().copied());
        let retired = !blocked.is_empty();
        for device in state.devices.values().filter(|d| state.isolated(d)) {
            if device.present_sources.is_empty() {
                return (Some(Vec::new()), decisions);
            }
            // Only a different device lost a source. The raw read and
            // review gates stay closed, and retired sections stay blocked.
            if retired && state.independent_review(device) {
                continue;
            }
            blocked.extend(device.present_sources.iter().copied());
        }
        let independent = (!blocked.is_empty()).then(|| {
            super::ContextSource::ALL
                .iter()
                .copied()
                .filter(|s| !blocked.contains(s))
                .collect()
        });
        (independent, decisions)
    }

    /// A replacement can legitimately use the same section. Rebuild only
    /// that part of the view from the current, verified workspace input.
    /// No past graph alias or merged attribute can identify a new source.
    pub(crate) fn replacement_seeds(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        independent: &[super::ContextSource],
        isolated: bool,
    ) -> Vec<(String, super::DeviceContextSections, i64)> {
        let Ok(state) = self.load_device_context_store(person) else {
            return Vec::new();
        };
        state
            .devices
            .values()
            .filter(|d| {
                state.attributable(d, workspace)
                    && d.present_sources.iter().any(|s| !independent.contains(s))
            })
            .filter_map(|d| {
                let mut sections = self.review_sections(person, &state, d)?;
                if isolated {
                    for &source in independent {
                        super::clear_section_field(&mut sections, source);
                    }
                }
                super::retire_mixed_reports(&mut sections);
                Some((d.device_id.clone(), sections, d.updated_at_ms))
            })
            .collect()
    }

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
        workspace: Option<&str>,
        viewer: Option<(&str, Option<&ReviewEligibility>)>,
    ) -> DeviceContextStatus {
        let owner = viewer.map(|(workspace, _)| workspace);
        let decisions = self.profile_decisions(person, state, workspace);
        let mut status = state.status(self, person, decisions.as_ref(), false);
        self.inner
            .device_context_runtime
            .overlay(person, &mut status);
        // Only a signed owner status read under the source lock can confirm
        // the briefing. Neither an upload acknowledgement nor a cached stage can.
        if state.single_review() {
            status.briefing_ready = false;
            status.distillation_stage = Some("failed".into());
            status.distillation_detail = Some("The saved review has not been verified.".into());
            return status;
        }
        // A sent, unfinished attempt with no live worker is an unknown
        // outcome. Only signed status can disclose the current retry ID.
        if let Some(device) = state.pending_upload(owner)
            && matches!(
                status.distillation_stage.as_deref(),
                None | Some("ready" | "failed")
            )
        {
            status.briefing_ready = false;
            if state.pending_after_removal() {
                // Pending without a running or failed stage is the existing
                // unfinished status. Never hide another device's failure.
                status.distillation_stage = None;
                status.distillation_detail = Some(
                    "A source was removed. This review can’t resume with the remaining data. Checking status won’t restart it."
                        .into(),
                );
                return status;
            }
            let Some(a) = state
                .attempt(device)
                .filter(|a| !a.legacy || a.review_workspace().is_some())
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
            } else if matches!(a.state, State::FailedProfile(_)) {
                status.distillation_stage = Some("failed".into());
                status.distillation_detail =
                    Some("I couldn't use the model's answer to prepare your plan.".into());
            } else if owner.is_some()
                && owner == a.workspace.as_deref()
                && !a.authorized(viewer.and_then(|(_, stamp)| stamp))
            {
                status.distillation_stage = Some("failed".into());
                status.distillation_detail =
                    Some("Analysis is on hold until your current assistant and permissions are verified.".into());
            } else if a.state.requested() && status.distillation_stage.as_deref() != Some("failed")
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

    pub fn bind_review_consent(&self, consent: std::sync::Weak<dyn super::ReviewConsent>) {
        use tilo_lock::MutexRecover as _;
        *self
            .inner
            .device_context_runtime
            .review_consent
            .lock_recover() = Some(consent);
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

    /// Recompute the same choice on status and click under the source lock.
    /// Only an explicit retry can create an attempt for an untracked upload.
    pub(super) async fn owner_review_status(
        &self,
        guard: &DeviceContextWrite,
        state: &DeviceContextStore,
        workspace: &str,
    ) -> (DeviceContextStatus, Option<(ReviewEligibility, State)>) {
        let person = &guard.person;
        let historical = state.pending_historical_review(workspace);
        let tracked = state
            .pending_upload(Some(workspace))
            .and_then(|d| state.attempt(d))
            .filter(|a| a.review_workspace() == Some(workspace) && a.state != State::Paused);
        let repeat = tracked.is_some_and(|a| a.state == State::SentUpdate);
        let grant = if historical || tracked.is_some() {
            self.current_review_consent(person, workspace).await
        } else {
            None
        };
        let mut status = self.context_status(
            person,
            state,
            Some(workspace),
            Some((workspace, grant.as_ref())),
        );
        let mut requested = State::Requested;
        // The pre-tracking publisher reported queued before a worker
        // claimed anything. Only an attempt can actually be queued here.
        if historical && status.distillation_stage.as_deref() == Some("queued") {
            status.distillation_stage = Some("failed".into());
            status.distillation_detail = Some("Analysis didn't finish.".into());
        }
        if (historical || repeat) && status.distillation_stage.as_deref() == Some("failed") {
            let binding = match &grant {
                Some(g) => {
                    self.ordinary_retry_binding(guard, state, workspace, g)
                        .await
                }
                None => None,
            };
            status.retry_id = self
                .inner
                .device_context_runtime
                .with(person, |runtime, _| {
                    let prior = runtime.ordinary_retry.take();
                    runtime.ordinary_retry = binding.map(|(key, revision)| {
                        requested = if repeat {
                            State::RepeatUpdate(revision)
                        } else {
                            State::RequestedUpdate(revision)
                        };
                        prior
                            .filter(|(old, _)| old == &key)
                            .unwrap_or_else(|| (key, uuid::Uuid::new_v4().to_string()))
                    });
                    runtime.ordinary_retry.as_ref().map(|(_, id)| id.clone())
                });
            if status.retry_id.is_some() {
                status.distillation_detail =
                    Some("Analysis didn't finish. Trying again may cost more.".into());
            }
        }
        (status, grant.map(|g| (g, requested)))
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
            if s.pending_historical_review(workspace) {
                return false;
            }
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
        if change != ConsentChange::Recover {
            self.forget_update_choice(person);
        }
        let (changed, _, _) = self.inner.device_context.mutate_strict(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                // Recheck under the writer, including when a suggestions grant
                // is renewed. Creating a legacy Sent here would permanently
                // conflate this choice with a retry handed to the provider.
                if state.single_review() || state.pending_historical_review(workspace) {
                    return Ok((false, false));
                }
                let mut changed = false;
                for device in state.devices.values().filter(|d| d.distillation_pending) {
                    if state.reviewed_version(device) {
                        continue;
                    }
                    let revision = state.input_version(device);
                    let previous = state.upload_attempts.get(&revision);
                    let legacy = if let Some(a) = previous {
                        if a.review_workspace() != Some(workspace) {
                            continue;
                        }
                        if a.state.update_revision().is_some() || a.state == State::SentUpdate {
                            if !enabled {
                                retire_update(&mut state.upload_attempts, &revision);
                                changed = true;
                            }
                            continue;
                        }
                        if !change.replaces(a, eligibility.as_ref()) {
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
                    // Replacing an offer for this version keeps its review depth.
                    // A generation change in carry_uploads starts over.
                    next.profile = previous.is_some_and(|a| a.profile);
                    next.profile_role_observed_ms =
                        previous.and_then(|a| a.profile_role_observed_ms);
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
        let guard = DeviceContextWrite::acquire(person).await;
        let current = self.review_queue(&guard, Some(workspace)).await?;
        let (status, eligibility) = self.owner_review_status(&guard, &current, workspace).await;
        if status.retry_id.as_deref() != Some(id) {
            return Err("That analysis is no longer waiting for a retry.".into());
        }
        let (grant, requested) = eligibility.ok_or(ERR_STALE_ANALYSIS)?;
        let ((), state, _) = self.inner.device_context.mutate_strict(
            person,
            &self.device_context_meta_path(person),
            MAX_META_STORE_BYTES,
            ERR_META_TOO_LARGE,
            |state| {
                state.validate()?;
                if *state != current {
                    return Err(ERR_STALE_ANALYSIS.to_owned());
                }
                let device = state
                    .pending_upload(Some(workspace))
                    .ok_or(ERR_STALE_ANALYSIS)?;
                let mut next = Attempt::new(Some(workspace));
                if let Some(previous) = state.attempt(device) {
                    next.legacy = previous.legacy;
                    next.profile = previous.profile;
                    next.profile_role_observed_ms = previous.profile_role_observed_ms;
                    if next.legacy && !state.proves_scope(self, person, workspace, device)? {
                        return Err(ERR_STALE_ANALYSIS.to_owned());
                    }
                } else if matches!(requested, State::RequestedUpdate(_)) {
                    next.legacy = true;
                } else {
                    return Err(ERR_STALE_ANALYSIS.to_owned());
                }
                next.eligibility = Some(grant);
                next.state = requested;
                state
                    .upload_attempts
                    .insert(state.input_version(device), next);
                Ok(((), true))
            },
        )?;
        if requested.update_revision().is_some() {
            self.forget_update_choice(person);
        }
        self.set_device_distillation_progress(
            person,
            Some("queued"),
            Some("Preparing to retry analysis…"),
            false,
        );
        let status = self.context_status(person, &state, Some(workspace), None);
        drop(guard);
        Ok(status)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        ClearDeviceContext, ContextSource, DistilledOpenLoop, tests::a_synced_device,
    };
    use super::*;
    use tilo_actions::remote::person_device_context::{
        CalendarData, CalendarEventItem, OpenLoopState,
    };

    #[tokio::test]
    async fn a_source_hold_preserves_independent_work_and_only_describes_known_removals() {
        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = crate::fixtures::hosting_device();
        let host = crate::fixtures::test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        let person = &owner.user_public_key;
        let target = (person, None);
        let mut original = a_synced_device("desk");
        original.enabled_sources.push(ContextSource::Calendar);
        original.sections.calendar = Some(CalendarData {
            events: vec![CalendarEventItem {
                title: "Stock take".into(),
                ..Default::default()
            }],
            ..Default::default()
        });
        services
            .sync_device_context(target, original)
            .await
            .unwrap();
        let input = services
            .person_pending_device_distillation(person, None)
            .await
            .unwrap();
        let job = |title: &str, source: &str| DistilledOpenLoop {
            title: title.to_owned(),
            state: OpenLoopState::Open,
            opened_evidence: title.to_owned(),
            source_refs: vec![source.to_owned()],
            provenance: "source-verified".into(),
            ..Default::default()
        };
        let jobs = [
            job("Prepare an inventory sheet", "src:cal-001"),
            job("Organize the pottery notes", "src:note-001"),
        ];
        let observed = services
            .reconcile_device_open_loops(person, &input, None, &jobs, &[])
            .await
            .unwrap();
        assert_eq!(observed.active.len(), 2);
        let independent = observed
            .active
            .iter()
            .find(|i| i.title == jobs[1].title)
            .unwrap();
        services
            .record_device_context_distillation(
                person,
                None,
                &input.device_id,
                &input.record_hash,
                "Complete",
                0,
            )
            .await
            .unwrap();
        let receipt = services
            .clear_device_context(
                target,
                ClearDeviceContext {
                    device_id: Some("desk".into()),
                    source: Some(ContextSource::Calendar),
                },
            )
            .await
            .unwrap();
        assert!(receipt.distillation_pending && receipt.distillation_stage.is_none());
        assert!(receipt.retry_id.is_none() && !receipt.briefing_ready);
        assert!(receipt.distillation_detail.as_deref().is_some_and(|detail| {
            detail == "A source was removed. This review can’t resume with the remaining data. Checking status won’t restart it."
        }));
        let remaining = services.read_device_open_loops(person);
        assert!(matches!(remaining.items.as_slice(), [only] if only == independent));
        let state = services.load_device_context_store(person).unwrap();
        let device = state.devices.get("desk").unwrap();
        assert!(state.isolated(device));
        assert!(!state.dispatchable(device, None));
        assert_eq!(device.present_sources, [ContextSource::Notes]);
        assert!(!services.is_current_device_distillation(person, &input));

        // Read the pre-change representation without rewriting stored state.
        check_missing_reason(&services, person, &state);
    }

    fn check_missing_reason(
        services: &PersonServices,
        person: &[u8; 32],
        state: &DeviceContextStore,
    ) {
        let mut old = serde_json::to_value(state).unwrap();
        let attempts = old["uploadAttempts"].as_object_mut().unwrap();
        assert_eq!(attempts.len(), 1);
        assert!(
            attempts
                .values_mut()
                .next()
                .unwrap()
                .as_object_mut()
                .unwrap()
                .remove("removed_source")
                .is_some()
        );
        let legacy: DeviceContextStore = serde_json::from_value(old).unwrap();
        let old_status = services.context_status(person, &legacy, None, None);
        assert_eq!(old_status.distillation_stage.as_deref(), Some("failed"));
        assert!(old_status.distillation_pending && old_status.retry_id.is_none());
        assert!(!legacy.pending_after_removal());
    }
}
