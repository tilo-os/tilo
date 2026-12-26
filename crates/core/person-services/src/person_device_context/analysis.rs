//! Explicit one-use analysis of one verified stored upload. No scheduler consumes this state.
mod publication;
mod state;
pub(super) use publication::Publication;

use super::{DeviceContextSections, PersonServices, ReviewConsent, person_device_context};
use crate::person_caller::redacted_argument;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;
use tilo_actions::remote::person_device_context::{
    ANALYSIS_FULL_VERSION, ANALYSIS_MAX_CALLS, AnalysisDayLimit, AnalysisHold,
    AnalysisOfferRequest, AnalysisStatus, AnalyzeOnceRequest,
};
use tilo_actions::remote::{ActionCallError, ExecutionLease, InvokeRequest};
use tilo_lock::MutexRecover as _;
use tilo_workspace_service::workspaces::providers::WorkspaceCall;

pub type AnalysisFuture<'a, T> =
    std::pin::Pin<Box<dyn Future<Output = Result<T, AnalysisHold>> + Send + 'a>>;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AnalysisScope {
    pub assistant: String,
    pub activation: String,
    pub route: String,
    pub model: String,
    pub destination: String,
    pub day_limit_micros: AnalysisDayLimit,
}

impl AnalysisScope {
    pub(super) fn revision(&self) -> Option<[u8; 32]> {
        Some(*blake3::hash(&serde_json::to_vec(self).ok()?).as_bytes())
    }
}

/// Clones share the original lease and claim. Only the durable transition consumes it.
#[derive(Clone)]
pub struct AnalysisInput {
    pub version: u8,
    pub person: [u8; 32],
    pub signer: [u8; 32],
    pub lease: Option<ExecutionLease>,
    pub workspace: String,
    pub scope: AnalysisScope,
    pub offer_id: String,
    pub expires_at_ms: i64,
    pub observed_at_ms: i64,
    pub device_id: String,
    learned_before: Option<blake3::Hash>,
    pub sections: DeviceContextSections,
}

/// Only an unspent offer or claim needs a projection of the verified upload.
pub enum AnalysisCheck<'a> {
    Current,
    Budget,
    /// Only a structural exclusion from the saved offer can expose an
    /// independent owner retry. Never translate a failed check into consent.
    OrdinaryRetry {
        /// An earlier one-call dispatch independently excludes a full offer.
        after_update: bool,
        sections: &'a DeviceContextSections,
        observed_at_ms: i64,
    },
    Offer {
        sections: &'a DeviceContextSections,
        observed_at_ms: i64,
    },
}

/// The same statement identifies an employment relation in Learned and
/// in the ordinary projections made from the source fields.
pub(crate) fn profile_work(organization: &str, job_title: &str) -> String {
    if job_title.trim().is_empty() {
        format!("You work at {organization}.")
    } else {
        format!("You work at {organization} as {job_title}.")
    }
}

/// Ground the ordinary dossier's typed edges in fields whose meaning is
/// established by the source. Never derive an edge by parsing model prose.
/// The same mapping reconstitutes a view from surviving learned facts.
pub fn supported_relations(
    sections: &DeviceContextSections,
) -> Vec<(String, person_device_context::DistilledRelationItem)> {
    let mut edges = Vec::new();
    if let Some(p) = sections.profile.as_ref()
        && !p.full_name.trim().is_empty()
        && !p.organization.trim().is_empty()
    {
        edges.push((
            profile_work(&p.organization, &p.job_title),
            person_device_context::DistilledRelationItem {
                subject: p.full_name.clone(),
                subject_kind: "person".into(),
                predicate: "works_at".into(),
                object_entity: p.organization.clone(),
                object_kind: "company".into(),
                source_refs: vec!["src:profile".into()],
                provenance: "source-verified".into(),
                ..Default::default()
            },
        ));
    }
    for (i, file) in sections.files.iter().flatten().take(150).enumerate() {
        if file.name.trim().is_empty() {
            continue;
        }
        for tool in &file.stack {
            if tool.trim().is_empty() {
                continue;
            }
            edges.push((
                format!("{} uses {tool}.", file.name),
                person_device_context::DistilledRelationItem {
                    subject: file.name.clone(),
                    subject_kind: "project".into(),
                    predicate: "uses_tool".into(),
                    object_entity: tool.clone(),
                    object_kind: "system".into(),
                    source_refs: vec![format!("src:file-{:03}", i.saturating_add(1))],
                    provenance: "source-verified".into(),
                    ..Default::default()
                },
            ));
        }
    }
    edges
}

enum Decision {
    Inspect(u8),
    CheckAppleNotes,
    Approve(AnalyzeOnceRequest),
}

fn decision(request: &InvokeRequest) -> Result<Decision, ActionCallError> {
    const INVALID: &str = "A current saved upload analysis request is required.";
    match request.target.address.action.as_str() {
        person_device_context::ANALYSIS_OFFER => {
            let args: AnalysisOfferRequest = redacted_argument(request, INVALID)?;
            match args {
                AnalysisOfferRequest::Status {
                    version: ANALYSIS_FULL_VERSION,
                } => return Ok(Decision::Inspect(ANALYSIS_FULL_VERSION)),
                AnalysisOfferRequest::CheckOrigin {
                    version: ANALYSIS_FULL_VERSION,
                    check_note_origin: person_device_context::NoteOrigin::AppleNotes,
                } => return Ok(Decision::CheckAppleNotes),
                _ => {}
            }
        }
        person_device_context::ANALYZE_ONCE => {
            let args: AnalyzeOnceRequest = redacted_argument(request, INVALID)?;
            if args.has_valid_shape() {
                return Ok(Decision::Approve(args));
            }
        }
        _ => return Err(ActionCallError::UnknownAction),
    }
    Err(ActionCallError::invalid_request(INVALID.to_owned()))
}

/// Only an ordinary, unattributed call can continue without an owner
/// selection. A revoked or failed proof cannot downgrade a write.
pub(super) enum OwnerFailure {
    Unattributed,
    Changed,
}

impl PersonServices {
    pub(super) fn analysis_host(&self) -> Result<Arc<dyn ReviewConsent>, AnalysisHold> {
        self.inner
            .device_context_runtime
            .review_consent
            .lock_recover()
            .as_ref()
            .and_then(std::sync::Weak::upgrade)
            .ok_or(AnalysisHold::Unavailable)
    }

    pub(crate) async fn analysis_scope(
        &self,
        person: &[u8; 32],
        workspace: &str,
        check: AnalysisCheck<'_>,
    ) -> Result<AnalysisScope, AnalysisHold> {
        if !self.owns_private_workspace(person, workspace).await {
            return Err(AnalysisHold::Changed);
        }
        self.analysis_host()?
            .analysis_scope(workspace, person, check)
            .await
    }

    async fn run_analysis_once(
        &self,
        person: &[u8; 32],
        workspace: &str,
        request: &AnalyzeOnceRequest,
        lease: Option<ExecutionLease>,
        signer: &[u8; 32],
    ) -> Result<AnalysisStatus, AnalysisHold> {
        let host = match self.analysis_host() {
            Ok(host) => host,
            Err(reason) => {
                return self
                    .pre_claim_refusal(person, workspace, signer, reason)
                    .await;
            }
        };
        let input = match self
            .claim_analysis_once(person, workspace, request, lease.clone(), signer)
            .await
        {
            Ok(input) => input,
            Err(reason) => {
                // A failed claim can also be a replay or an indeterminate
                // storage failure. Only certify an intact, unspent slot.
                return self
                    .pre_claim_refusal(person, workspace, signer, reason)
                    .await;
            }
        };
        // A claim is an irreversible decision, including interruption before the
        // first call. From this point the only successes are a proved result or spent.
        if lease.as_ref().is_some_and(|lease| !lease.is_live())
            || self
                .analysis_scope(person, workspace, AnalysisCheck::Budget)
                .await
                .as_ref()
                != Ok(&input.scope)
            || host.execute_analysis(&input).await.is_err()
        {
            return Ok(AnalysisStatus::Consumed);
        }
        if lease.as_ref().is_some_and(|lease| !lease.is_live()) {
            return Err(AnalysisHold::Changed);
        }
        // Only a current, durable result may be returned. Never echo the model directly.
        let status = self
            .checked_analysis_status(person, workspace, signer, request.version)
            .await?;
        match status {
            outcome @ (AnalysisStatus::Learned { .. } | AnalysisStatus::Held { .. }) => Ok(outcome),
            _ => Err(AnalysisHold::Incomplete),
        }
    }

    fn live_context_owner(
        &self,
        call: WorkspaceCall<'_>,
        workspace: &str,
        certificate: &tilo_user_identity::DeviceCert,
    ) -> bool {
        call.caller
            .execution_lease()
            .as_ref()
            .is_none_or(ExecutionLease::is_live)
            && self
                .check_analysis_signer(
                    &certificate.user_public_key,
                    workspace,
                    &certificate.device_public_key,
                )
                .as_ref()
                == Ok(certificate)
    }

    pub(super) async fn signed_context_owner<'a>(
        &self,
        call: WorkspaceCall<'a>,
        request: &InvokeRequest,
    ) -> Result<(&'a tilo_user_identity::DeviceCert, String), OwnerFailure> {
        use OwnerFailure::{Changed, Unattributed};
        let person = Self::direct_person_device(call).ok_or(Unattributed)?;
        let certificate = call.certificate.ok_or(Unattributed)?;
        let id = call.workspace.ok_or(Unattributed)?;
        let workspace = id.to_string();
        // A certified connection alone is insufficient. Require a fresh signature
        // over this exact workspace, invocation, action and argument.
        if request.signed.is_none() {
            return Err(Unattributed);
        }
        let current = self.copy_now(id).ok_or(Changed)?;
        let proof = tilo_server_protocol::invocation::verify_invocation(
            &workspace,
            request,
            &current.peer.governance().revocations(),
            tilo_clock::unix_now_ns(),
        )
        .map_err(|_| Changed)?;
        if proof != *certificate {
            return Err(Changed);
        }
        if request.on_behalf_of.is_some()
            || request.confirmation.is_some()
            || request.asks
            || call.caller.forwarder().is_some()
            || call.caller.program_image().is_some()
            || !self.owns_for_person(&person, &workspace)
            || !self.live_context_owner(call, &workspace, certificate)
        {
            return Err(Unattributed);
        }
        let private = self.owns_private_workspace(&person, &workspace).await;
        // A signer lost during the membership read is never a legacy call.
        if !self.owns_for_person(&person, &workspace)
            || !self.live_context_owner(call, &workspace, certificate)
        {
            return Err(Changed);
        }
        if !private {
            return Err(Unattributed);
        }
        Ok((certificate, workspace))
    }

    pub(super) async fn signed_analysis_once(
        &self,
        call: WorkspaceCall<'_>,
        request: &InvokeRequest,
    ) -> Result<Value, ActionCallError> {
        let (certificate, workspace) = self
            .signed_context_owner(call, request)
            .await
            .map_err(|_| ActionCallError::UnknownAction)?;
        let person = certificate.user_public_key;
        let signer = &certificate.device_public_key;
        let outcome = match decision(request)? {
            // The same signed owner and lease checks surround this answer.
            // No offer, stored profile, agent or budget is needed for wire support.
            Decision::CheckAppleNotes => AnalysisStatus::NoteOriginSupported {
                version: ANALYSIS_FULL_VERSION,
                note_origin: person_device_context::NoteOrigin::AppleNotes,
            },
            Decision::Inspect(version) => self
                .checked_analysis_status(&person, &workspace, signer, version)
                .await
                .unwrap_or_else(|reason| AnalysisStatus::Held { reason }),
            Decision::Approve(approval) => self
                .run_analysis_once(
                    &person,
                    &workspace,
                    &approval,
                    call.caller.execution_lease(),
                    signer,
                )
                .await
                .unwrap_or_else(|reason| AnalysisStatus::Held { reason }),
        };
        if !self.owns_private_workspace(&person, &workspace).await
            || !self.live_context_owner(call, &workspace, certificate)
        {
            return Err(ActionCallError::UnknownAction);
        }
        serde_json::to_value(outcome).map_err(|_| ActionCallError::Refused {
            reason: "The analysis status is unavailable.".to_owned(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::{PersonCaller, caller_may_device_context};
    use super::*;
    use serde_json::json;

    #[test]
    fn analysis_once_has_no_agent_entry_even_for_the_persons_own_assistant() {
        let person = [7; 32];
        let owner = PersonCaller::Person {
            person,
            workspace: "local".into(),
        };
        for action in [
            person_device_context::ANALYSIS_OFFER,
            person_device_context::ANALYZE_ONCE,
        ] {
            assert!(caller_may_device_context(&owner, action));
            for own in [true, false] {
                let agent = PersonCaller::Agent {
                    person,
                    id: "scout".into(),
                    name: "Scout".into(),
                    workspace: "local".into(),
                    own,
                };
                assert!(!caller_may_device_context(&agent, action));
            }
        }
    }

    #[test]
    fn analysis_once_status_and_existing_retry_cannot_authorize_a_call() {
        use person_device_context::{ANALYSIS_OFFER, ANALYZE_ONCE, DISTILL};
        let inspect = json!({"version":3});
        let consent = json!({"version":3, "offerId":"12".repeat(32),
            "expiresAtMs":1_800_000_000_000_i64,"approval":"learnFromSavedContextOnce"});
        let check = |action: &str, args: &Value| {
            decision(&InvokeRequest::plain(
                person_device_context::target(action),
                args.as_object().unwrap().clone(),
            ))
        };

        assert!(matches!(
            check(ANALYSIS_OFFER, &inspect),
            Ok(Decision::Inspect(ANALYSIS_FULL_VERSION))
        ));
        assert!(matches!(
            check(ANALYZE_ONCE, &consent),
            Ok(Decision::Approve(_))
        ));
        for version in [1, 2] {
            let mut old = consent.clone();
            old["version"] = json!(version);
            assert!(check(ANALYZE_ONCE, &old).is_err());
            old["version"] = json!(3);
            old["approval"] = json!("analyzeCurrentSavedVersionOnce");
            assert!(check(ANALYZE_ONCE, &old).is_err());
            assert!(check(ANALYSIS_OFFER, &json!({"version":version})).is_err());
        }
        assert!(check(ANALYSIS_OFFER, &consent).is_err());
        assert!(check(ANALYZE_ONCE, &inspect).is_err());
        assert!(check(DISTILL, &consent).is_err());
        let retry = json!({"retryId":"sensitive-fixture"});
        for action in [ANALYSIS_OFFER, ANALYZE_ONCE] {
            let Err(ActionCallError::InvalidRequest { reason }) = check(action, &retry) else {
                panic!("expected a redacted request error");
            };
            assert!(!reason.contains("sensitive-fixture"));
        }
    }
}
