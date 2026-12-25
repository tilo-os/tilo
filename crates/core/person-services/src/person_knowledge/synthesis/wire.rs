//! The model's `Tier1GraphSynthesisOutput` contract. Keep this separate from
//! the action DTOs: model output carries neither authority nor entity IDs.
use serde::Deserialize;

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Tier1GraphSynthesisOutput {
    pub(super) organizations: Option<Vec<MasteredOrganization>>,
    pub(super) people: Option<Vec<MasteredPerson>>,
    pub(super) projects: Option<Vec<MasteredProject>>,
    pub(super) goals_and_commitments: Option<Vec<MasteredGoalOrCommitment>>,
    pub(super) relations: Option<Vec<SemanticRelation>>,
    pub(super) tensions: Option<Vec<ReadBetweenLinesTension>>,
    pub(super) rejected_non_entities: Option<Vec<RejectedNonEntity>>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MasteredOrganization {
    pub(super) canonical_name: String,
    pub(super) domains: Vec<String>,
    pub(super) aliases: Vec<String>,
    pub(super) sphere: String,
    pub(super) stage: String,
    pub(super) summary: String,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MasteredPerson {
    pub(super) canonical_name: String,
    pub(super) aliases: Vec<String>,
    pub(super) emails: Vec<String>,
    pub(super) phones: Vec<String>,
    pub(super) sphere: String,
    pub(super) role: String,
    pub(super) organization: String,
    pub(super) tier: String,
    pub(super) preferred_language: String,
    pub(super) birthday: String,
    pub(super) summary: String,
    pub(super) disambiguation_note: String,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MasteredProject {
    pub(super) canonical_name: String,
    pub(super) organization: String,
    pub(super) sphere: String,
    pub(super) stage: String,
    pub(super) summary: String,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct MasteredGoalOrCommitment {
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) owner: String,
    pub(super) organization: String,
    pub(super) sphere: String,
    pub(super) status: String,
    pub(super) target_date_iso: String,
    pub(super) summary: String,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct SemanticRelation {
    pub(super) subject: String,
    pub(super) subject_kind: String,
    pub(super) predicate: String,
    pub(super) object: String,
    pub(super) object_kind: String,
    pub(super) epistemic: String,
    pub(super) confidence: String,
    pub(super) valid_from: String,
    pub(super) evidence: String,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct ReadBetweenLinesTension {
    pub(super) kind: String,
    pub(super) title: String,
    pub(super) detail: String,
    pub(super) involved_entities: Vec<String>,
    pub(super) source_refs: Vec<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub(super) struct RejectedNonEntity {
    pub(super) raw_name: String,
    pub(super) identifier: String,
    pub(super) reason: String,
}
