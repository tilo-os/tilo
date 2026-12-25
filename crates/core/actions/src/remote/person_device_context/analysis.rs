//! Explicit, bounded learning from one verified saved version.

use super::{ContextSource, Deserialize, Serialize};

pub const ANALYSIS_OFFER: &str = "analysis-offer";
pub const ANALYZE_ONCE: &str = "analyze-once";
pub const ANALYSIS_FULL_VERSION: u8 = 3;
pub const ANALYSIS_MAX_CALLS: u8 = 6;

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalysisOfferRequest {
    pub version: u8,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AnalyzeOnceRequest {
    pub version: u8,
    pub offer_id: String,
    pub expires_at_ms: i64,
    pub approval: AnalysisApproval,
}

#[derive(Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", try_from = "String")]
pub enum AnalysisApproval {
    #[default]
    LearnFromCurrentSavedVersionOnce,
    RetryFailedProfileOnce,
}

impl AnalysisApproval {
    fn original(&self) -> bool {
        *self == Self::LearnFromCurrentSavedVersionOnce
    }
}

impl TryFrom<String> for AnalysisApproval {
    type Error = &'static str;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        match value.as_str() {
            "learnFromCurrentSavedVersionOnce" => Ok(Self::LearnFromCurrentSavedVersionOnce),
            "retryFailedProfileOnce" => Ok(Self::RetryFailedProfileOnce),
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

#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum AnalysisStatus {
    /// The timestamp records the saved content on the host, not a sender clock.
    /// The cap is the daily limit in USD micros, not a quotation or remaining balance.
    FullOffered {
        version: u8,
        /// Older peers must reject the extra field rather than present the
        /// historical-upload disclosure for a potentially billable repeat.
        #[serde(default, skip_serializing_if = "AnalysisApproval::original")]
        approval: AnalysisApproval,
        generation: String,
        recorded_at_ms: i64,
        offer_id: String,
        expires_at_ms: i64,
        parts: u32,
        enabled_sources: Vec<ContextSource>,
        model: String,
        destination: String,
        day_limit_micros: u64,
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
}

impl AnalyzeOnceRequest {
    #[must_use]
    pub fn has_valid_shape(&self) -> bool {
        self.version == ANALYSIS_FULL_VERSION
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
            "approval":"learnFromCurrentSavedVersionOnce"
        });
        let valid = |v| from_value::<AnalyzeOnceRequest>(v).is_ok_and(|a| a.has_valid_shape());
        assert!(valid(action.clone()));
        for v in [0, 1, 2, 4] {
            action["version"] = json!(v);
            assert!(!valid(action.clone()));
        }
        action["version"] = json!(3);
        for other in ["analyzeCurrentSavedVersionOnce", "analyzeSavedUploadOnce"] {
            action["approval"] = json!(other);
            assert!(!valid(action.clone()));
        }
        assert!(!valid(json!({"retryId":"fiction"})));
        assert!(from_value::<AnalysisOfferRequest>(action).is_err());
    }

    #[test]
    fn the_offer_keeps_server_time_and_an_exact_revision() {
        let wire = json!({
            "state":"fullOffered","version":3,"generation":"9007199254740993",
            "recordedAtMs":1_797_518_850_000_i64, "expiresAtMs":1_800_000_000_000_i64,
            "model":"Example", "destination":"Example provider","dayLimitMicros":2_000_000,
            "offerId":"ab".repeat(32),"parts":3,"enabledSources":["notes"],"maxCalls":6
        });
        let status: AnalysisStatus = from_value(wire.clone()).unwrap();
        assert_eq!(to_value(status).unwrap(), wire);
        assert_eq!(
            to_value(AnalysisStatus::Learned { facts: 2 }).unwrap(),
            json!({"state":"learned","facts":2})
        );
    }
}
