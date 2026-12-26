//! One-call choices on historical input share the upload writer and attempt.
use super::super::analysis::{AnalysisCheck, AnalysisScope};
use super::{Attempt, DeviceContextStore, DeviceContextWrite, PersonServices, State};
use std::collections::BTreeMap;

impl Attempt {
    pub(in super::super) async fn current_update(
        &self,
        services: &PersonServices,
        person: &[u8; 32],
        workspace: &str,
    ) -> Option<AnalysisScope> {
        let expected = self.state.update_revision()?;
        if self.review_workspace() != Some(workspace)
            || !self.authorized(
                services
                    .current_review_consent(person, workspace)
                    .await
                    .as_ref(),
            )
        {
            return None;
        }
        let scope = services
            .analysis_scope(person, workspace, AnalysisCheck::Current)
            .await
            .ok()?;
        (scope.revision()? == expected).then_some(scope)
    }
}

// Retire the worker id too. A result already in flight cannot publish after
// withdrawal. A subsequent choice requires a current grant and reviewed route.
pub(super) fn retire_update(attempts: &mut BTreeMap<String, Attempt>, revision: &str) {
    if let Some(attempt) = attempts.get_mut(revision) {
        match attempt.state {
            State::RequestedUpdate(_) => {
                attempts.remove(revision);
            }
            State::SentUpdate | State::RepeatUpdate(_) => {
                attempt.state = State::SentUpdate;
                attempt.id = uuid::Uuid::new_v4().to_string();
                attempt.eligibility = None;
            }
            _ => {}
        }
    }
}

impl PersonServices {
    pub(super) fn forget_update_choice(&self, person: &[u8; 32]) {
        self.inner
            .device_context_runtime
            .with(person, |runtime, _| {
                runtime.ordinary_retry = None;
            });
    }

    /// The same writer serializes cancellation and the provider handoff.
    /// A scope change can release a queued first choice, never a sent one.
    pub(in super::super) async fn review_queue(
        &self,
        guard: &DeviceContextWrite,
        workspace: Option<&str>,
    ) -> Result<DeviceContextStore, String> {
        let person = &guard.person;
        let current = self.load_device_context_store(person)?;
        let Some(workspace) = workspace else {
            return Ok(current);
        };
        let Some((revision, queued)) = current.upload_attempts.iter().find(|(_, a)| {
            a.review_workspace() == Some(workspace) && a.state.update_revision().is_some()
        }) else {
            return Ok(current);
        };
        if current.upload_attempts.len() != 1 || !queued.legacy {
            return Err(super::ERR_STALE_ANALYSIS.to_owned());
        }
        if queued
            .current_update(self, person, workspace)
            .await
            .is_some()
        {
            return Ok(current);
        }
        let mut next = current.clone();
        retire_update(&mut next.upload_attempts, revision);
        let state = self.write_context_metadata(person, &current, next)?;
        self.forget_update_choice(person);
        self.set_device_distillation_progress(
            person,
            Some("failed"),
            Some("Analysis stopped."),
            false,
        );
        Ok(state)
    }
}
