//! Explicit, bounded learning from one verified saved version.

use std::num::NonZeroU64;

use super::{ContextSource, Deserialize, NoteOrigin, Serialize};

pub const ANALYSIS_OFFER: &str = "analysis-offer";
pub const ANALYZE_ONCE: &str = "analyze-once";
pub const ANALYSIS_FULL_VERSION: u8 = 3;
pub const ANALYSIS_MAX_CALLS: u8 = 7;

#[derive(Serialize, Deserialize)]
#[serde(untagged, rename_all_fields = "camelCase", deny_unknown_fields)]
pub enum AnalysisOfferRequest {
    Status {
        version: u8,
    },
    /// A selected scan can check the receiver before there is an upload.
    /// This does not inspect, grant or change a review.
    CheckOrigin {
        version: u8,
        check_note_origin: NoteOrigin,
    },
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalyzeOnceRequest {
    pub version: u8,
    pub offer_id: String,
    pub expires_at_ms: i64,
    pub approval: AnalysisApproval,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum AnalysisApproval {
    // Read historical actions without accepting them for a new handoff.
    LearnFromCurrentSavedVersionOnce,
    RetryFailedProfileOnce,
    LearnFromSavedContextOnce,
    RetryFailedSavedContextOnce,
    LearnFromSavedContextOnceUnmetered,
    RetryFailedSavedContextOnceUnmetered,
}

/// The Notes switch covers a combined, signed collection of documents.
/// The origin of a row never establishes its author.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnalysisNotesScope {
    MixedSavedExcerpts,
}

impl TryFrom<String> for AnalysisApproval {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "learnFromCurrentSavedVersionOnce" => Ok(Self::LearnFromCurrentSavedVersionOnce),
            "retryFailedProfileOnce" => Ok(Self::RetryFailedProfileOnce),
            "learnFromSavedContextOnce" => Ok(Self::LearnFromSavedContextOnce),
            "retryFailedSavedContextOnce" => Ok(Self::RetryFailedSavedContextOnce),
            "learnFromSavedContextOnceUnmetered" => Ok(Self::LearnFromSavedContextOnceUnmetered),
            "retryFailedSavedContextOnceUnmetered" => {
                Ok(Self::RetryFailedSavedContextOnceUnmetered)
            }
            _ => Err("expected explicit approval of one full review"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnalysisHold {
    UnverifiedUpload,
    DeltaUpload,
    Changed,
    Unavailable,
    Paused,
    Withdrawn,
    AlreadyAttempted,
    Budget,
    Incomplete,
    Expired,
    SpendLimitRequired,
}

/// The workspace's spending setting for an eligible review. A stop cannot be offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "serde_json::Value")]
pub enum AnalysisDayLimit {
    Unmetered,
    #[serde(untagged)]
    Finite(NonZeroU64),
}

impl AnalysisDayLimit {
    pub fn from_setting(limit: Option<u64>) -> Result<Self, AnalysisHold> {
        match limit {
            None => Ok(Self::Unmetered),
            Some(amount) => NonZeroU64::new(amount)
                .map(Self::Finite)
                .ok_or(AnalysisHold::SpendLimitRequired),
        }
    }

    #[must_use]
    pub const fn micros(self) -> Option<u64> {
        match self {
            Self::Finite(amount) => Some(amount.get()),
            Self::Unmetered => None,
        }
    }
}

impl TryFrom<serde_json::Value> for AnalysisDayLimit {
    type Error = &'static str;

    fn try_from(value: serde_json::Value) -> Result<Self, Self::Error> {
        // Only the explicit wire string can express the absence of a ceiling.
        match value {
            serde_json::Value::String(s) if s == "unmetered" => Ok(Self::Unmetered),
            value => value
                .as_u64()
                .and_then(NonZeroU64::new)
                .map(Self::Finite)
                .ok_or("expected positive daily limit in micros or unmetered"),
        }
    }
}

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AnalysisStatus {
    /// The timestamp records the saved content on the host, not a sender clock.
    /// A finite cap is the daily limit in USD micros, independent of remaining balance.
    FullOffered {
        version: u8,
        /// A failed first profile may already have incurred a charge.
        /// No six-call decision can authorize either new intent.
        approval: AnalysisApproval,
        #[serde(skip_serializing_if = "Option::is_none")]
        notes_scope: Option<AnalysisNotesScope>,
        generation: String,
        recorded_at_ms: i64,
        offer_id: String,
        expires_at_ms: i64,
        parts: u32,
        enabled_sources: Vec<ContextSource>,
        model: String,
        destination: String,
        day_limit_micros: AnalysisDayLimit,
        max_calls: u8,
    },
    Held {
        reason: AnalysisHold,
    },
    Consumed,
    Learned {
        facts: u32,
    },
    /// Only a signed refusal of this submission before the claim can
    /// authorize showing a fresh choice. A passive read never returns it.
    NotStarted {
        reason: AnalysisHold,
    },
    NoteOriginSupported {
        version: u8,
        note_origin: NoteOrigin,
    },
}

impl AnalyzeOnceRequest {
    #[must_use]
    pub fn has_valid_shape(&self) -> bool {
        self.version == ANALYSIS_FULL_VERSION
            && matches!(
                self.approval,
                AnalysisApproval::LearnFromSavedContextOnce
                    | AnalysisApproval::RetryFailedSavedContextOnce
                    | AnalysisApproval::LearnFromSavedContextOnceUnmetered
                    | AnalysisApproval::RetryFailedSavedContextOnceUnmetered
            )
            && self.expires_at_ms > 0
            && self.offer_id.len() == 64
            && self
                .offer_id
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn both_owner_actions_are_excluded_from_reconnect_replay() {
        use crate::remote::{person_device_context as context, person_initiative as initiative};
        for verb in [ANALYSIS_OFFER, ANALYZE_ONCE] {
            let mut target = context::target(verb);
            assert!(initiative::is_snapshot(&target));
            target.address.resource = "other".into();
            assert!(!initiative::is_snapshot(&target));
            let mut wrong = context::target(verb);
            wrong.provider = "other".into();
            assert!(!initiative::is_snapshot(&wrong));
        }
        assert!(!initiative::is_snapshot(&context::target(context::STATUS)));
    }

    #[test]
    fn a_prior_approval_or_a_retry_cannot_authorize_learning() {
        let mut action = json!({
            "version":3, "offerId":"ab".repeat(32), "expiresAtMs":1_800_000_000_000_i64,
            "approval":"learnFromSavedContextOnce"
        });
        let valid = |v| from_value::<AnalyzeOnceRequest>(v).is_ok_and(|a| a.has_valid_shape());
        assert!(valid(action.clone()));
        for v in [0, 1, 2, 4] {
            action["version"] = json!(v);
            assert!(!valid(action.clone()));
        }
        action["version"] = json!(3);
        for intent in [
            "retryFailedSavedContextOnce",
            "learnFromSavedContextOnceUnmetered",
            "retryFailedSavedContextOnceUnmetered",
        ] {
            action["approval"] = json!(intent);
            assert!(valid(action.clone()));
            let mut extra = action.clone();
            extra["dayLimitMicros"] = json!("unmetered");
            assert!(!valid(extra));
        }
        for other in [
            "analyzeCurrentSavedVersionOnce",
            "analyzeSavedUploadOnce",
            "learnFromCurrentSavedVersionOnce",
            "retryFailedProfileOnce",
        ] {
            action["approval"] = json!(other);
            assert!(!valid(action.clone()));
        }
        assert!(!valid(json!({"retryId":"fiction"})));
        assert!(from_value::<AnalysisOfferRequest>(action).is_err());
    }

    #[test]
    fn only_a_specific_origin_check_can_return_the_receivers_support() {
        let wire = json!({"version":3,"checkNoteOrigin":"appleNotes"});
        let request = from_value::<AnalysisOfferRequest>(wire.clone()).unwrap();
        assert!(matches!(request, AnalysisOfferRequest::CheckOrigin { .. }));
        assert_eq!(to_value(request).unwrap(), wire);
        let old = json!({"version":3});
        let status = from_value::<AnalysisOfferRequest>(old.clone()).unwrap();
        assert!(matches!(status, AnalysisOfferRequest::Status { .. }));
        assert_eq!(to_value(status).unwrap(), old);
        for bad in [json!(null), json!("other"), json!(true)] {
            assert!(
                from_value::<AnalysisOfferRequest>(json!({"version":3,"checkNoteOrigin":bad}))
                    .is_err()
            );
        }
        assert!(from_value::<AnalysisOfferRequest>(json!({"version":3,"checkNoteOrigin":"appleNotes","approval":"learnFromSavedContextOnce"})).is_err());
        let reply = AnalysisStatus::NoteOriginSupported {
            version: 3,
            note_origin: NoteOrigin::AppleNotes,
        };
        assert_eq!(
            to_value(reply).unwrap(),
            json!({"state":"noteOriginSupported","version":3,"noteOrigin":"appleNotes"})
        );
    }

    #[test]
    fn the_offer_keeps_server_time_and_an_exact_revision() {
        let wire = json!({
            "state":"fullOffered","version":3,"generation":"9007199254740993",
            "recordedAtMs":1_797_518_850_000_i64, "expiresAtMs":1_800_000_000_000_i64,
            "model":"Example", "destination":"Example provider","dayLimitMicros":2_000_000,
            "offerId":"ab".repeat(32),"parts":3,"enabledSources":["notes"],"maxCalls":7,
            "approval":"learnFromSavedContextOnce","notesScope":"mixedSavedExcerpts"
        });
        let status: AnalysisStatus = from_value(wire.clone()).unwrap();
        assert_eq!(to_value(status).unwrap(), wire);
        let mut unlimited = wire.clone();
        unlimited["dayLimitMicros"] = json!("unmetered");
        unlimited["approval"] = json!("learnFromSavedContextOnceUnmetered");
        let status: AnalysisStatus = from_value(unlimited.clone()).unwrap();
        assert_eq!(to_value(status).unwrap(), unlimited);
        for bad in [
            json!(null),
            json!(""),
            json!(0),
            json!(-1),
            json!(1.5),
            json!(true),
            json!("100"),
            json!("Unmetered"),
            json!({"unmetered":null}),
            json!([]),
        ] {
            unlimited["dayLimitMicros"] = bad;
            assert!(from_value::<AnalysisStatus>(unlimited.clone()).is_err());
        }
        unlimited.as_object_mut().unwrap().remove("dayLimitMicros");
        assert!(from_value::<AnalysisStatus>(unlimited).is_err());
        let mut missing = wire;
        missing.as_object_mut().unwrap().remove("approval");
        assert!(from_value::<AnalysisStatus>(missing).is_err());
        assert_eq!(
            to_value(AnalysisStatus::Learned { facts: 2 }).unwrap(),
            json!({"state":"learned","facts":2})
        );
    }
}
