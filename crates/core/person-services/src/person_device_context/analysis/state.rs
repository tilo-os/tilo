//! One signed review. Only handoff ordinals and a verified learning receipt survive restart.
use super::super::{
    AnalysisRecord, DeviceContextRuntime, DeviceContextStore, DeviceContextWrite, DeviceSummary,
    ERR_META_TOO_LARGE, MAX_META_STORE_BYTES, MAX_SUMMARY_BYTES, initial,
};
use super::ANALYSIS_MAX_CALLS;
use super::{
    ANALYSIS_FULL_VERSION, AnalysisCheck, AnalysisHold, AnalysisInput, AnalysisScope,
    AnalysisStatus, AnalyzeOnceRequest, DeviceContextSections, PersonServices,
};
use tilo_actions::remote::person_device_context::{
    AnalysisApproval, AnalysisDayLimit, AnalysisNotesScope, ContextSource,
};

const OFFER_MS: i64 = 10 * 60 * 1000;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Review {
    Historical,
    FailedProfile,
}

impl Review {
    fn approval(self, limit: AnalysisDayLimit) -> AnalysisApproval {
        use AnalysisApproval::{
            LearnFromSavedContextOnce, LearnFromSavedContextOnceUnmetered,
            RetryFailedSavedContextOnce, RetryFailedSavedContextOnceUnmetered,
        };
        match (self, limit) {
            (Self::Historical, AnalysisDayLimit::Finite(_)) => LearnFromSavedContextOnce,
            (Self::Historical, AnalysisDayLimit::Unmetered) => LearnFromSavedContextOnceUnmetered,
            (Self::FailedProfile, AnalysisDayLimit::Finite(_)) => RetryFailedSavedContextOnce,
            (Self::FailedProfile, AnalysisDayLimit::Unmetered) => {
                RetryFailedSavedContextOnceUnmetered
            }
        }
    }
}

struct Verified {
    revision: String,
    review: Review,
    observed_at_ms: i64,
    parts: u32,
    enabled: Vec<ContextSource>,
    sections: DeviceContextSections,
}

fn fingerprint(value: impl serde::Serialize) -> Result<String, AnalysisHold> {
    let bytes = serde_json::to_vec(&value).map_err(|_| AnalysisHold::Unavailable)?;
    Ok(blake3::hash(&bytes).to_hex().to_string())
}

impl DeviceContextStore {
    fn saved_review(
        &self,
        workspace: &str,
        device: &super::super::DeviceSummary,
    ) -> Result<Review, AnalysisHold> {
        if self.upload_attempts.is_empty() {
            return Ok(Review::Historical);
        }
        let Some(attempt) = self.attempt(device).filter(|a| {
            self.upload_attempts.len() == 1
                && a.workspace.as_deref() == Some(workspace)
                && a.profile
                && !a.legacy
                && a.eligibility.is_none()
                && a.reviewed.is_none()
        }) else {
            return Err(AnalysisHold::AlreadyAttempted);
        };
        match attempt.state {
            initial::State::FailedProfile(_) => Ok(Review::FailedProfile),
            // A read during the original worker must not spend the peer's
            // one-time decision. Sent alone cannot say how the turn ended.
            initial::State::Sent
                if device.distillation_pending && self.publication.analysis_once.is_none() =>
            {
                Err(AnalysisHold::Incomplete)
            }
            _ => Err(AnalysisHold::AlreadyAttempted),
        }
    }

    // No fallback to the latest device, a partial transfer or an inherited input.
    fn review_device(&self) -> Result<&DeviceSummary, AnalysisHold> {
        use AnalysisHold::{AlreadyAttempted, Changed, Paused, UnverifiedUpload, Withdrawn};
        if !self.withdrawn_at.is_empty() {
            return Err(Withdrawn);
        }
        if self
            .upload_attempts
            .values()
            .any(|a| a.state == initial::State::Paused)
        {
            return Err(Paused);
        }
        if !self.review_attempts.is_empty() {
            return Err(AlreadyAttempted);
        }
        if self.devices.len() != 1 || !(1..u64::MAX).contains(&self.publication.generation) {
            return Err(Changed);
        }
        let device = self.devices.values().next().ok_or(UnverifiedUpload)?;
        if matches!(
            self.publication.analysis_once,
            Some(AnalysisRecord::Published { .. })
        ) {
            if device.distillation_pending
                || device.distilled_hash != device.content_hash
                || device.distilled_at_ms == 0
                || device.distilled_facts_count == 0
                || device.life_summary.trim().is_empty()
            {
                return Err(Changed);
            }
        } else if !device.distillation_pending
            || !device.distilled_hash.is_empty()
            || device.distilled_at_ms != 0
            || device.distilled_facts_count != 0
        {
            return Err(AlreadyAttempted);
        }
        Ok(device)
    }

    fn saved_candidate(&self, workspace: &str) -> Result<(&DeviceSummary, Review), AnalysisHold> {
        let device = self.review_device()?;
        Ok((device, self.saved_review(workspace, device)?))
    }

    // Only a reason to leave the version untouched. The signed action must
    // still prove the sealed copy, receipt, workspace, signer and current scope.
    pub(in super::super) fn pending_historical_review(&self, workspace: &str) -> bool {
        self.publication.analysis_once.is_none()
            && matches!(self.saved_candidate(workspace), Ok((_, Review::Historical)))
    }

    fn verified_evidence(
        &self,
        person: &[u8; 32],
        workspace: &str,
        device: &DeviceSummary,
        load: impl FnOnce(&str) -> Result<DeviceContextSections, String>,
    ) -> Result<(DeviceContextSections, String), AnalysisHold> {
        use AnalysisHold::{Unavailable, UnverifiedUpload};
        let id = &device.device_id;
        let slot = self.slots.get(id).ok_or(UnverifiedUpload)?;
        let receipt = self.receipts.get(id).ok_or(UnverifiedUpload)?;
        if device.present_sources.is_empty() || self.slots.len() != 1 || self.receipts.len() != 1 {
            return Err(UnverifiedUpload);
        }
        // This is the host's content timestamp. No capture time is in the receipt.
        if !(1..=DeviceContextRuntime::now_ms()).contains(&device.updated_at_ms) {
            return Err(UnverifiedUpload);
        }
        if receipt.is_conditional_update() {
            return Err(AnalysisHold::DeltaUpload);
        }
        // committed_sections checks the sealed slot against the stored byte digest.
        // The original verifier also reconstructs the sender hash and every part.
        let sections = load(id).map_err(|_| Unavailable)?;
        if !receipt
            .proves_full_transfer(workspace, device, || Ok(sections.clone()))
            .map_err(|_| UnverifiedUpload)?
        {
            return Err(UnverifiedUpload);
        }
        let revision = fingerprint((
            "full-saved-review-v3",
            person,
            workspace,
            self.publication.generation,
            self.input_version(device),
            device.updated_at_ms,
            id,
            slot,
            receipt,
            &device.enabled_sources,
            &device.present_sources,
        ))?;
        Ok((sections, revision))
    }

    fn verified_upload(
        &self,
        person: &[u8; 32],
        workspace: &str,
        load: impl FnOnce(&str) -> Result<DeviceContextSections, String>,
    ) -> Result<Verified, AnalysisHold> {
        use AnalysisHold::UnverifiedUpload;
        let (device, review) = self.saved_candidate(workspace)?;
        let receipt = self
            .receipts
            .get(&device.device_id)
            .ok_or(UnverifiedUpload)?;
        if receipt.whole && review != Review::FailedProfile {
            return Err(UnverifiedUpload);
        }
        let (sections, revision) = self.verified_evidence(person, workspace, device, load)?;
        // Keep the historical contract byte-for-byte. A repeat requires a
        // distinct decision bound to the exact failed dispatch.
        let revision = match self.attempt(device) {
            // The dispatch tag is part of existing published revisions. The
            // owner's spend-specific intent is bound separately below.
            Some(attempt) => fingerprint((
                &revision,
                AnalysisApproval::RetryFailedSavedContextOnce,
                attempt,
            ))?,
            None => revision,
        };
        Ok(Verified {
            revision,
            review,
            observed_at_ms: device.updated_at_ms,
            parts: u32::try_from(receipt.part_count()).map_err(|_| UnverifiedUpload)?,
            enabled: device.enabled_sources.clone(),
            sections,
        })
    }
}

impl Verified {
    fn offer_check(&self) -> AnalysisCheck<'_> {
        AnalysisCheck::Offer {
            sections: &self.sections,
            observed_at_ms: self.observed_at_ms,
        }
    }

    fn notes_scope(&self) -> Option<AnalysisNotesScope> {
        self.enabled
            .contains(&ContextSource::Notes)
            .then_some(AnalysisNotesScope::MixedSavedExcerpts)
    }

    fn binding(&self, scope: &AnalysisScope) -> Result<String, AnalysisHold> {
        if scope.assistant.is_empty() || scope.activation.is_empty() {
            return Err(AnalysisHold::Paused);
        }
        if scope.route.is_empty() || scope.model.is_empty() || scope.destination.is_empty() {
            return Err(AnalysisHold::Unavailable);
        }
        // Recreated from the verified upload at every handoff and release.
        fingerprint((
            &self.revision,
            scope,
            self.review.approval(scope.day_limit_micros),
            self.notes_scope(),
            ANALYSIS_MAX_CALLS,
        ))
    }
}

fn offer(
    binding: &str,
    previous: Option<blake3::Hash>,
    signer: &[u8; 32],
    expires: i64,
) -> Result<String, AnalysisHold> {
    // Only a new choice may use a full provider window. Version the
    // expiring offer, never the fingerprint of a completed review.
    let domain = ("learn-saved-context-v3-profile-window", ANALYSIS_MAX_CALLS);
    fingerprint((
        domain,
        binding,
        previous.map(|h| h.to_hex().to_string()),
        signer,
        expires,
    ))
}

fn check_expiry(expires: i64, now: i64) -> Result<(), AnalysisHold> {
    if expires <= now || expires > now.saturating_add(OFFER_MS) {
        return Err(AnalysisHold::Expired);
    }
    Ok(())
}

impl PersonServices {
    // One live workspace snapshot for both certificate and effective access.
    // An authenticated connection and the offer's old signer are insufficient.
    pub(super) fn check_analysis_signer(
        &self,
        person: &[u8; 32],
        workspace: &str,
        signer: &[u8; 32],
    ) -> Result<tilo_user_identity::DeviceCert, AnalysisHold> {
        use AnalysisHold::Changed;
        let id = collab_types::WorkspaceId::parse(workspace).ok_or(Changed)?;
        let copy = self.copy_now(id).ok_or(Changed)?;
        let peer = &copy.peer;
        let cert = peer.verified_device(signer).ok_or(Changed)?;
        let now = tilo_clock::wall();
        let owner = hex::encode(person);
        let access = peer.permissions(*signer, now).map_err(|_| Changed)?;
        if cert.user_public_key != *person
            || !cert.is_root_signed_device()
            || cert.is_expired_at(tilo_clock::unix_now_ns())
            || peer.governance().signer_revoked(&cert)
        {
            return Err(Changed);
        }
        if !matches!(peer.role(signer, now), Ok(collab_types::Role::Owner)) {
            return Err(Changed);
        }
        if access.person_id() != Some(owner.as_str()) || access.policy.is_blocked(&owner) {
            return Err(Changed);
        }
        Ok(cert)
    }

    fn check_analysis_input(&self, input: &AnalysisInput) -> Result<(), AnalysisHold> {
        self.check_analysis_signer(&input.person, &input.workspace, &input.signer)?;
        if input.lease.as_ref().is_some_and(|lease| !lease.is_live()) {
            return Err(AnalysisHold::Changed);
        }
        check_expiry(input.expires_at_ms, DeviceContextRuntime::now_ms())
    }

    // Capture only a fingerprint. The live receipt must independently pass
    // the full transfer verifier on every read, claim, handoff and publication.
    pub(in super::super) async fn profile_receipt(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
        state: &DeviceContextStore,
        device: &super::super::DeviceSummary,
    ) -> Option<[u8; 32]> {
        let workspace = workspace?;
        let attempt = state.attempt(device)?;
        let receipt = state.receipts.get(&device.device_id)?;
        let slot = state.slots.get(&device.device_id)?;
        if attempt.workspace.as_deref() != Some(workspace)
            || attempt.legacy
            || attempt.reviewed.is_some()
            || state.devices.len() != 1
            || !self.owns_private_workspace(person, workspace).await
        {
            return None;
        }
        let active = self
            .analysis_host()
            .ok()?
            .profile_activation(workspace, person)
            .await
            .ok()?;
        let bytes = serde_json::to_vec(&(
            person,
            workspace,
            active,
            state.input_version(device),
            &attempt.id,
            device.updated_at_ms,
            slot,
            receipt,
        ))
        .ok()?;
        Some(*blake3::hash(&bytes).as_bytes())
    }

    async fn analysis_upload(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Result<(DeviceContextStore, Verified), AnalysisHold> {
        let state = self
            .load_device_context_store(person)
            .map_err(|_| AnalysisHold::Unavailable)?;
        self.check_staged_uploads(person, workspace, &state)?;
        let verified = state.verified_upload(person, workspace, |id| {
            self.committed_sections(person, &state, id)
        })?;
        if let Some(device) = state.devices.values().next()
            && let Some(initial::State::FailedProfile(proof)) =
                state.attempt(device).map(|a| a.state)
            && self
                .profile_receipt(person, Some(workspace), &state, device)
                .await
                != Some(proof)
        {
            return Err(AnalysisHold::Changed);
        }
        Ok((state, verified))
    }

    /// A signed ordinary retry is a different decision from a saved review.
    /// Prove the same committed upload, then ask the host whether this input
    /// is excluded from a full offer. Never infer that from an offer error.
    pub(in super::super) async fn ordinary_retry_binding(
        &self,
        guard: &DeviceContextWrite,
        state: &DeviceContextStore,
        workspace: &str,
        grant: &super::super::ReviewEligibility,
    ) -> Option<(String, [u8; 32])> {
        let person = &guard.person;
        let device = state.review_device().ok()?;
        let previous = state.attempt(device);
        if state.publication.analysis_once.is_some()
            || state.receipts.get(&device.device_id)?.whole
            || !(state.upload_attempts.is_empty()
                || (state.upload_attempts.len() == 1
                    && previous.is_some_and(|a| {
                        a.legacy
                            && a.review_workspace() == Some(workspace)
                            && a.state == initial::State::SentUpdate
                    })))
        {
            return None;
        }
        self.check_staged_uploads(person, workspace, state).ok()?;
        let (sections, revision) = state
            .verified_evidence(person, workspace, device, |id| {
                self.committed_sections(person, state, id)
            })
            .ok()?;
        let check = AnalysisCheck::OrdinaryRetry {
            sections: &sections,
            observed_at_ms: device.updated_at_ms,
            after_update: previous.is_some(),
        };
        let scope = self.analysis_scope(person, workspace, check).await.ok()?;
        let route = scope.revision()?;
        Some((fingerprint((revision, previous, route, grant)).ok()?, route))
    }

    // Reload under the ordinary cache writer too. No watcher notification:
    // no review scheduler or other device should be woken by this transition.
    fn save_analysis_record(
        &self,
        guard: &DeviceContextWrite,
        snapshot: &DeviceContextStore,
        next: AnalysisRecord,
        input: &AnalysisInput,
    ) -> Result<(), AnalysisHold> {
        let person = &guard.person;
        self.inner
            .device_context
            .mutate_strict_quiet(
                person,
                &self.device_context_meta_path(person),
                MAX_META_STORE_BYTES,
                ERR_META_TOO_LARGE,
                |state| {
                    state.validate()?;
                    if state != snapshot {
                        return Ok((Err(AnalysisHold::Changed), false));
                    }
                    if let Err(reason) = self.check_analysis_input(input) {
                        return Ok((Err(reason), false));
                    }
                    state.publication.analysis_once = Some(next);
                    Ok((Ok(()), true))
                },
            )
            .map_err(|_| AnalysisHold::Unavailable)?
            .0
    }

    // The metadata contains only fact fingerprints. Always consult the ordinary
    // learned resource, including after restart or a person's edit or removal.
    fn confirm_learning(
        &self,
        person: &[u8; 32],
        workspace: &str,
        assistant: &str,
        expected: &[String],
    ) -> Result<Vec<(String, String)>, AnalysisHold> {
        let learned = self
            .learned_about(workspace)
            .ok_or(AnalysisHold::Incomplete)?;
        let mut missing = expected.iter().collect::<std::collections::BTreeSet<_>>();
        if missing.is_empty() || missing.len() != expected.len() {
            return Err(AnalysisHold::Incomplete);
        }
        let owner = hex::encode(person);
        let mut matched = Vec::new();
        for (id, fact) in learned.facts.iter() {
            if !fact.is_about(&owner)
                || fact.by.as_deref() != Some(assistant)
                || fact.is_confirmed()
                || fact.starts_on.is_some()
                || fact.ends_on.is_some()
            {
                continue;
            }
            if missing.remove(
                &crate::person_learned::review_fingerprint(id, fact)
                    .map_err(|_| AnalysisHold::Incomplete)?,
            ) {
                matched.push((fact.text.clone(), fact.source.clone()));
            }
        }
        if !missing.is_empty() {
            return Err(AnalysisHold::Incomplete);
        }
        Ok(matched)
    }

    /// The graph is a view of the same memory, never a second saved answer.
    /// Forgetting or correcting a fact, replacing the source, or losing the
    /// signer removes the projection without erasing any unrelated graph data.
    pub(crate) async fn learned_dossier(
        &self,
        person: &[u8; 32],
        workspace: &str,
    ) -> Option<super::person_device_context::ExecutiveDossierRecord> {
        let guard = DeviceContextWrite::acquire(person).await;
        let state = self.load_device_context_store(person).ok()?;
        let AnalysisRecord::Published {
            facts, assistant, ..
        } = state.publication.analysis_once.as_ref()?
        else {
            return None;
        };
        // Apply exactly the ordinary verified briefing gate, including
        // current primary membership, activation, policy and original signer.
        self.verified_briefing(&guard, &state, Some(workspace))
            .await
            .ok()?;
        let (_, upload) = self.analysis_upload(person, workspace).await.ok()?;
        let device = state.devices.values().next()?;
        let matched = self
            .confirm_learning(person, workspace, assistant, facts)
            .ok()?;
        let relations = super::supported_relations(&upload.sections)
            .into_iter()
            .filter_map(|(text, edge)| {
                let source = format!("[{}]", edge.source_refs.first()?);
                matched.contains(&(text, source)).then_some(edge)
            })
            .collect::<Vec<_>>();
        (!relations.is_empty()).then_some(super::person_device_context::ExecutiveDossierRecord {
            relations,
            updated_at_ms: device.distilled_at_ms,
            ..Default::default()
        })
    }

    pub(super) async fn checked_analysis_status(
        &self,
        person: &[u8; 32],
        workspace: &str,
        signer: &[u8; 32],
        version: u8,
    ) -> Result<AnalysisStatus, AnalysisHold> {
        if version != ANALYSIS_FULL_VERSION {
            return Err(AnalysisHold::Changed);
        }
        let guard = DeviceContextWrite::acquire(person).await;
        self.analysis_status_locked(&guard, workspace, signer, version)
            .await
    }

    async fn analysis_status_locked(
        &self,
        guard: &DeviceContextWrite,
        workspace: &str,
        signer: &[u8; 32],
        version: u8,
    ) -> Result<AnalysisStatus, AnalysisHold> {
        let person = &guard.person;
        // Older summaries and fact receipts cannot prove this contract.
        // They are spent even when their writer already cleared pending.
        self.check_analysis_signer(person, workspace, signer)?;
        let prior = self
            .review_queue(guard, Some(workspace))
            .await
            .map_err(|_| AnalysisHold::Unavailable)?;
        if let Some(record) = &prior.publication.analysis_once
            && !matches!(
                record,
                AnalysisRecord::Published { .. }
                    | AnalysisRecord::Retired
                    | AnalysisRecord::Isolated { .. }
            )
        {
            return Ok(AnalysisStatus::Consumed);
        }
        let (state, upload) = self.analysis_upload(person, workspace).await?;
        let check = if state.publication.analysis_once.is_none() {
            upload.offer_check()
        } else {
            AnalysisCheck::Current
        };
        let scope = self.analysis_scope(person, workspace, check).await?;
        let binding = upload.binding(&scope)?;
        let approval = upload.review.approval(scope.day_limit_micros);
        self.check_analysis_signer(person, workspace, signer)?;
        match &state.publication.analysis_once {
            Some(AnalysisRecord::Published {
                binding: saved,
                signer: original,
                facts,
                summary,
                workspace: approved,
                revision,
                assistant,
            }) => {
                let device = state
                    .devices
                    .values()
                    .next()
                    .ok_or(AnalysisHold::Incomplete)?;
                // Only an already published, fully verified historical receipt
                // can still be read with its old binding. Never issue or claim it.
                let matches = saved == &binding
                    || (approval == AnalysisApproval::LearnFromSavedContextOnce
                        && *saved == fingerprint((&upload.revision, &scope))?);
                if !matches
                    || revision != &upload.revision
                    || assistant != &scope.assistant
                    || original != signer
                    || workspace != approved
                    || facts.len() != device.distilled_facts_count as usize
                    || *summary != fingerprint(&device.life_summary)?
                {
                    return Err(AnalysisHold::Changed);
                }
                Ok(AnalysisStatus::Learned {
                    facts: u32::try_from(
                        self.confirm_learning(person, workspace, &scope.assistant, facts)?
                            .len(),
                    )
                    .map_err(|_| AnalysisHold::Incomplete)?,
                })
            }
            Some(AnalysisRecord::Retired | AnalysisRecord::Isolated { .. }) => {
                Err(AnalysisHold::Changed)
            }
            Some(_) => Ok(AnalysisStatus::Consumed),
            None => {
                let expires_at_ms = DeviceContextRuntime::now_ms().saturating_add(OFFER_MS);
                let offer_id = offer(
                    &binding,
                    self.learned_version(workspace)
                        .map_err(|_| AnalysisHold::Unavailable)?,
                    signer,
                    expires_at_ms,
                )?;
                Ok(AnalysisStatus::FullOffered {
                    version,
                    approval,
                    notes_scope: upload.notes_scope(),
                    generation: state.publication.generation.to_string(),
                    recorded_at_ms: upload.observed_at_ms,
                    offer_id,
                    expires_at_ms,
                    parts: upload.parts,
                    enabled_sources: upload.enabled,
                    model: scope.model,
                    destination: scope.destination,
                    day_limit_micros: scope.day_limit_micros,
                    max_calls: ANALYSIS_MAX_CALLS,
                })
            }
        }
    }

    // The usual status and Continue action share the same verification as
    // analysis-offer. Never accept a cached "ready" after a correction or pause.
    pub(in super::super) async fn verified_briefing(
        &self,
        guard: &DeviceContextWrite,
        state: &DeviceContextStore,
        viewer: Option<&str>,
    ) -> Result<super::super::DeviceContextStatus, tilo_actions::remote::ActionCallError> {
        let refused = || tilo_actions::remote::ActionCallError::Refused {
            reason: "The saved review could not be verified.".to_owned(),
        };
        let Some(AnalysisRecord::Published {
            workspace, signer, ..
        }) = &state.publication.analysis_once
        else {
            return Err(refused());
        };
        if viewer != Some(workspace.as_str())
            || !matches!(
                self.analysis_status_locked(guard, workspace, signer, ANALYSIS_FULL_VERSION)
                    .await,
                Ok(AnalysisStatus::Learned { .. })
            )
        {
            return Err(refused());
        }
        let mut status = state.summarize(state.devices.values().cloned().collect());
        self.inner
            .device_context_runtime
            .overlay(&guard.person, &mut status);
        status.distillation_stage = Some("ready".to_owned());
        status.distillation_detail = None;
        status.briefing_ready = true;
        Ok(status)
    }

    pub(super) async fn pre_claim_refusal(
        &self,
        person: &[u8; 32],
        workspace: &str,
        signer: &[u8; 32],
        reason: AnalysisHold,
    ) -> Result<AnalysisStatus, AnalysisHold> {
        if reason == AnalysisHold::AlreadyAttempted {
            return Err(reason);
        }
        let _guard = DeviceContextWrite::acquire(person).await;
        self.check_analysis_signer(person, workspace, signer)?;
        let state = self
            .load_device_context_store(person)
            .map_err(|_| AnalysisHold::Unavailable)?;
        if state.publication.analysis_once.is_some() {
            return Err(AnalysisHold::AlreadyAttempted);
        }
        // An unavailable route (for example a paused primary) can be
        // refused definitively only when the original receipt still reads.
        // Never treat storage uncertainty as a new decision.
        if reason == AnalysisHold::Unavailable {
            self.analysis_upload(person, workspace).await?;
        }
        Ok(AnalysisStatus::NotStarted { reason })
    }

    pub(crate) async fn claim_analysis_once(
        &self,
        person: &[u8; 32],
        workspace: &str,
        request: &AnalyzeOnceRequest,
        lease: Option<tilo_actions::remote::ExecutionLease>,
        signer: &[u8; 32],
    ) -> Result<AnalysisInput, AnalysisHold> {
        use AnalysisHold::{AlreadyAttempted, Changed};
        if !request.has_valid_shape() {
            return Err(Changed);
        }
        let guard = DeviceContextWrite::acquire(person).await;

        let (state, upload) = self.analysis_upload(person, workspace).await?;
        if state.publication.analysis_once.is_some() {
            return Err(AlreadyAttempted);
        }
        check_expiry(request.expires_at_ms, DeviceContextRuntime::now_ms())?;
        let scope = self
            .analysis_scope(person, workspace, upload.offer_check())
            .await?;
        if request.approval != upload.review.approval(scope.day_limit_micros) {
            return Err(Changed);
        }
        let learned_before = self
            .learned_version(workspace)
            .map_err(|_| AnalysisHold::Unavailable)?;
        let offer_id = offer(
            &upload.binding(&scope)?,
            learned_before,
            signer,
            request.expires_at_ms,
        )?;
        if offer_id != request.offer_id {
            return Err(Changed);
        }
        let input = AnalysisInput {
            version: request.version,
            learned_before,
            device_id: state.devices.keys().next().ok_or(Changed)?.clone(),
            observed_at_ms: upload.observed_at_ms,
            lease,
            person: *person,
            workspace: workspace.to_owned(),
            scope,
            signer: *signer,
            offer_id,
            expires_at_ms: request.expires_at_ms,
            sections: upload.sections,
        };
        self.save_analysis_record(
            &guard,
            &state,
            AnalysisRecord::FullReview {
                offer: input.offer_id.clone(),
                handed_off: 0,
            },
            &input,
        )?;
        Ok(input)
    }

    async fn current_learning(
        &self,
        input: &AnalysisInput,
        ordinal: u8,
    ) -> Result<(DeviceContextStore, String, String), AnalysisHold> {
        self.check_analysis_input(input)?;
        let (state, upload) = self
            .analysis_upload(&input.person, &input.workspace)
            .await?;
        let Some(AnalysisRecord::FullReview {
            offer: expected,
            handed_off,
        }) = &state.publication.analysis_once
        else {
            return Err(AnalysisHold::AlreadyAttempted);
        };
        if *handed_off != ordinal {
            return Err(AnalysisHold::AlreadyAttempted);
        }
        let scope = self
            .analysis_scope(&input.person, &input.workspace, AnalysisCheck::Current)
            .await?;
        let binding = upload.binding(&scope)?;
        if input.version != ANALYSIS_FULL_VERSION
            || input.observed_at_ms != upload.observed_at_ms
            || input.sections != upload.sections
            || input.scope != scope
            || expected != &input.offer_id
            || state.devices.keys().next() != Some(&input.device_id)
            || self
                .learned_version(&input.workspace)
                .map_err(|_| AnalysisHold::Unavailable)?
                != input.learned_before
            || *expected
                != offer(
                    &binding,
                    input.learned_before,
                    &input.signer,
                    input.expires_at_ms,
                )?
        {
            return Err(AnalysisHold::Changed);
        }
        self.check_analysis_input(input)?;
        Ok((state, binding, upload.revision))
    }

    /// Each reviewed call consumes its own position just before handoff.
    /// No saved position is ever resumed by a scheduler or a later invocation.
    pub(crate) async fn begin_learning_stage(
        &self,
        input: &AnalysisInput,
        stage: u8,
    ) -> Result<(), AnalysisHold> {
        if !(1..=ANALYSIS_MAX_CALLS).contains(&stage) {
            return Err(AnalysisHold::AlreadyAttempted);
        }
        let guard = DeviceContextWrite::acquire(&input.person).await;
        let (record, _, _) = self
            .current_learning(input, stage.saturating_sub(1))
            .await?;
        self.save_analysis_record(
            &guard,
            &record,
            AnalysisRecord::FullReview {
                offer: input.offer_id.clone(),
                handed_off: stage,
            },
            input,
        )
    }

    /// One source generation, one recorded batch. A prepared receipt is
    /// unreadable as a result until every exact CRDT fact exists.
    pub async fn complete_learning(
        &self,
        input: &AnalysisInput,
        summary: &str,
        updates: Vec<(
            String,
            String,
            Option<tilo_workspace_agent::learned::Observation>,
        )>,
    ) -> Result<(), AnalysisHold> {
        if summary.trim().is_empty() || summary.len() > MAX_SUMMARY_BYTES || updates.is_empty() {
            return Err(AnalysisHold::Incomplete);
        }
        let guard = DeviceContextWrite::acquire(&input.person).await;
        let (state, binding, revision) = self.current_learning(input, ANALYSIS_MAX_CALLS).await?;
        let count = u32::try_from(updates.len()).map_err(|_| AnalysisHold::Incomplete)?;
        let summary_digest = fingerprint(summary.trim())?;
        let summary = summary.to_owned();
        let this = self.clone();
        let input = input.clone();
        tokio::task::spawn_blocking(move || {
            this.keep_reviewed_facts(
                &input.person,
                &input.workspace,
                &input.scope.assistant,
                input.learned_before,
                &updates,
                |facts| {
                    // This callback runs in the blocking worker under the
                    // Learned writer. The roster or permission may have changed
                    // while we waited. Reuse the full current authorization
                    // before publishing either the receipt or the document.
                    let current = tokio::runtime::Handle::current().block_on(this.analysis_scope(
                        &input.person,
                        &input.workspace,
                        AnalysisCheck::Current,
                    ));
                    if current.as_ref() != Ok(&input.scope) {
                        return Err("The review is no longer authorized.".to_owned());
                    }
                    this.inner
                        .device_context
                        .mutate_strict_quiet(
                            &guard.person,
                            &this.device_context_meta_path(&guard.person),
                            MAX_META_STORE_BYTES,
                            ERR_META_TOO_LARGE,
                            |current| {
                                current.validate()?;
                                if current != &state {
                                    return Ok((Err(AnalysisHold::Changed), false));
                                }
                                if let Err(hold) = this.check_analysis_input(&input) {
                                    return Ok((Err(hold), false));
                                }
                                let Some(device) = current.devices.values_mut().next() else {
                                    return Ok((Err(AnalysisHold::Changed), false));
                                };
                                super::super::finish_review(
                                    device,
                                    &summary,
                                    count,
                                    DeviceContextRuntime::now_ms(),
                                );
                                current.publication.analysis_once =
                                    Some(AnalysisRecord::Published {
                                        workspace: input.workspace.clone(),
                                        binding,
                                        revision,
                                        assistant: input.scope.assistant.clone(),
                                        summary: summary_digest,
                                        signer: input.signer,
                                        facts,
                                    });
                                Ok((Ok(()), true))
                            },
                        )?
                        .0
                        .map_err(|_| "The reviewed source changed.".to_owned())
                },
            )
            .map_err(|_| AnalysisHold::Incomplete)
        })
        .await
        .map_err(|_| AnalysisHold::Unavailable)?
    }
}

#[cfg(test)]
mod tests;
