//! Controlled, folder-backed, bi-temporal knowledge graph contract
//! (`so.tilo.assistant` / `assistant.knowledge`).

use std::collections::BTreeMap;
use std::fmt;

use serde::{Deserialize, Serialize};

remote_target!(tilo_app_id::apps::ASSISTANT, "assistant.knowledge");

// Read-only verbs
pub const STATUS: &str = "status";
pub const RECALL: &str = "recall";
pub const GRAPH: &str = "graph";
pub const READ_BETWEEN_LINES: &str = "read-between-lines";

// Write verbs
pub const DEFINE_CONCEPT: &str = "define-concept";
pub const UPSERT_ENTITY: &str = "upsert-entity";
pub const MERGE_ENTITIES: &str = "merge-entities";
pub const ASSERT_CLAIM: &str = "assert-claim";
pub const SUPERSEDE_CLAIM: &str = "supersede-claim";
pub const INGEST_UPDATE: &str = "ingest-update";
pub const SYNC_DISK: &str = "sync-disk";

// Person-only confirmation / conflict resolution verb
pub const CONFIRM: &str = "confirm";

pub const DEFAULT_RECALL_MAX_BYTES: usize = 4_096;
pub const MAX_RECALL_MAX_BYTES: usize = 32_768;
pub const MAX_RECALL_HOPS: u8 = 2;

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum KnowledgeSphere {
    PrimaryCompany,
    SecondaryEntity,
    Personal,
    Family,
    External,
    #[default]
    General,
}

impl KnowledgeSphere {
    pub const ALL: [Self; 6] = [
        Self::PrimaryCompany,
        Self::SecondaryEntity,
        Self::Personal,
        Self::Family,
        Self::External,
        Self::General,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PrimaryCompany => "primary-company",
            Self::SecondaryEntity => "secondary-entity",
            Self::Personal => "personal",
            Self::Family => "family",
            Self::External => "external",
            Self::General => "general",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().replace('_', "-").as_str() {
            "primary-company" | "company" | "work" => Some(Self::PrimaryCompany),
            "secondary-entity" | "secondary" | "advisory" => Some(Self::SecondaryEntity),
            "personal" | "personal-friend" => Some(Self::Personal),
            "family" => Some(Self::Family),
            "external" | "vendor" | "investor" | "customer" | "customer-lead" => {
                Some(Self::External)
            }
            "general" => Some(Self::General),
            _ => None,
        }
    }
}

impl fmt::Display for KnowledgeSphere {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum EntityKind {
    Company,
    Person,
    Project,
    System,
    Deal,
    Account,
    Team,
    Workflow,
    Goal,
    #[default]
    Topic,
    Document,
}

impl EntityKind {
    pub const ALL: [Self; 11] = [
        Self::Company,
        Self::Person,
        Self::Project,
        Self::System,
        Self::Deal,
        Self::Account,
        Self::Team,
        Self::Workflow,
        Self::Goal,
        Self::Topic,
        Self::Document,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Company => "company",
            Self::Person => "person",
            Self::Project => "project",
            Self::System => "system",
            Self::Deal => "deal",
            Self::Account => "account",
            Self::Team => "team",
            Self::Workflow => "workflow",
            Self::Goal => "goal",
            Self::Topic => "topic",
            Self::Document => "document",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let t = raw.trim().to_ascii_lowercase();
        Self::ALL.into_iter().find(|k| k.as_str() == t)
    }
}

impl fmt::Display for EntityKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Predicate {
    Owns,
    WorksAt,
    ReportsTo,
    RoleIs,
    #[default]
    StatusIs,
    DependsOn,
    BlockedBy,
    Decided,
    CommittedTo,
    Targets,
    MetricIs,
    RiskIs,
    UsesTool,
    PartnerOf,
    SubsidiaryOf,
    GuarantorFor,
    CovenantOf,
    DefinedAs,
    MemberOf,
    AssignedTo,
    RelatesToConcept,
    TrajectoryIs,
    TensionWith,
    SubtextIs,
}

impl Predicate {
    pub const ALL: [Self; 24] = [
        Self::Owns,
        Self::WorksAt,
        Self::ReportsTo,
        Self::RoleIs,
        Self::StatusIs,
        Self::DependsOn,
        Self::BlockedBy,
        Self::Decided,
        Self::CommittedTo,
        Self::Targets,
        Self::MetricIs,
        Self::RiskIs,
        Self::UsesTool,
        Self::PartnerOf,
        Self::SubsidiaryOf,
        Self::GuarantorFor,
        Self::CovenantOf,
        Self::DefinedAs,
        Self::MemberOf,
        Self::AssignedTo,
        Self::RelatesToConcept,
        Self::TrajectoryIs,
        Self::TensionWith,
        Self::SubtextIs,
    ];

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Owns => "owns",
            Self::WorksAt => "works_at",
            Self::ReportsTo => "reports_to",
            Self::RoleIs => "role_is",
            Self::StatusIs => "status_is",
            Self::DependsOn => "depends_on",
            Self::BlockedBy => "blocked_by",
            Self::Decided => "decided",
            Self::CommittedTo => "committed_to",
            Self::Targets => "targets",
            Self::MetricIs => "metric_is",
            Self::RiskIs => "risk_is",
            Self::UsesTool => "uses_tool",
            Self::PartnerOf => "partner_of",
            Self::SubsidiaryOf => "subsidiary_of",
            Self::GuarantorFor => "guarantor_for",
            Self::CovenantOf => "covenant_of",
            Self::DefinedAs => "defined_as",
            Self::MemberOf => "member_of",
            Self::AssignedTo => "assigned_to",
            Self::RelatesToConcept => "relates_to_concept",
            Self::TrajectoryIs => "trajectory_is",
            Self::TensionWith => "tension_with",
            Self::SubtextIs => "subtext_is",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let norm = raw.trim().to_ascii_lowercase().replace('-', "_");
        Self::ALL.into_iter().find(|p| p.as_str() == norm)
    }

    /// Whether omitting `slotKey` defaults to `"default"` for O(1) single-valued replacement.
    #[must_use]
    pub const fn is_single_valued(self) -> bool {
        matches!(
            self,
            Self::StatusIs | Self::RoleIs | Self::ReportsTo | Self::TrajectoryIs | Self::Targets
        )
    }

    /// Whether incoming edges of this predicate propagate 1-hop downstream ripple impact.
    #[must_use]
    pub const fn propagates_ripple(self) -> bool {
        matches!(
            self,
            Self::DependsOn
                | Self::BlockedBy
                | Self::CommittedTo
                | Self::Owns
                | Self::GuarantorFor
                | Self::PartnerOf
        )
    }
}

impl fmt::Display for Predicate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum EpistemicKind {
    #[default]
    Observed,
    Subtext,
    Inferred,
}

impl EpistemicKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Observed => "observed",
            Self::Subtext => "subtext",
            Self::Inferred => "inferred",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "observed" | "fact" | "source-verified" => Some(Self::Observed),
            "subtext" => Some(Self::Subtext),
            "inferred" | "derived" | "hypothesis" => Some(Self::Inferred),
            _ => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ConfidenceLevel {
    High,
    #[default]
    Medium,
    Low,
}

impl ConfidenceLevel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::High => "high",
            Self::Medium => "medium",
            Self::Low => "low",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "high" => Some(Self::High),
            "medium" | "med" => Some(Self::Medium),
            "low" => Some(Self::Low),
            _ => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "camelCase")]
pub enum KnowledgeAuthority {
    DecisionModel,
    #[default]
    LargeModel,
    Person,
}

impl KnowledgeAuthority {
    #[must_use]
    pub const fn rank(self) -> u8 {
        match self {
            Self::DecisionModel => 0,
            Self::LargeModel => 1,
            Self::Person => 2,
        }
    }

    #[must_use]
    pub const fn may_overwrite(self, existing: Self) -> bool {
        self.rank() >= existing.rank()
    }

    #[must_use]
    pub const fn is_person(self) -> bool {
        matches!(self, Self::Person)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::DecisionModel => "decisionModel",
            Self::LargeModel => "largeModel",
            Self::Person => "person",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw
            .trim()
            .to_ascii_lowercase()
            .replace(['-', '_'], "")
            .as_str()
        {
            "decisionmodel" | "decision" => Some(Self::DecisionModel),
            "largemodel" | "large" | "model" | "agent" => Some(Self::LargeModel),
            "person" | "human" | "user" => Some(Self::Person),
            _ => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateEventKind {
    Meeting,
    Ticket,
    Email,
    Chat,
    Document,
    Distillation,
    #[default]
    Sync,
}

impl UpdateEventKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Meeting => "meeting",
            Self::Ticket => "ticket",
            Self::Email => "email",
            Self::Chat => "chat",
            Self::Document => "document",
            Self::Distillation => "distillation",
            Self::Sync => "sync",
        }
    }

    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "meeting" => Some(Self::Meeting),
            "ticket" | "issue" => Some(Self::Ticket),
            "email" | "mail" => Some(Self::Email),
            "chat" | "message" => Some(Self::Chat),
            "document" | "doc" => Some(Self::Document),
            "distillation" | "distill" => Some(Self::Distillation),
            "sync" => Some(Self::Sync),
            _ => None,
        }
    }
}

#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "kebab-case")]
pub enum ContradictionKind {
    AuthorityConflict,
    #[default]
    SayVsDoTension,
    RepeatedSlip,
    SilentDependency,
    CompetingClaim,
}

impl ContradictionKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AuthorityConflict => "authority-conflict",
            Self::SayVsDoTension => "say-vs-do-tension",
            Self::RepeatedSlip => "repeated-slip",
            Self::SilentDependency => "silent-dependency",
            Self::CompetingClaim => "competing-claim",
        }
    }
}

wire_structs! {
    camel_def ConceptRecord {
        id: String,
        slug: String,
        pref_label: String,
        @vec alt_labels: Vec<String>,
        definition: String,
        @str scope_note: String,
        sphere: KnowledgeSphere,
        @vec broader: Vec<String>,
        @vec narrower: Vec<String>,
        @vec related: Vec<String>,
        source_ref: String,
        @str excerpt: String,
        authority: KnowledgeAuthority,
        @str by: String,
        created_at_ms: i64,
        updated_at_ms: i64,
    }

    camel_def EntityRecord {
        id: String,
        slug: String,
        kind: EntityKind,
        sphere: KnowledgeSphere,
        canonical_name: String,
        @vec aliases: Vec<String>,
        @str summary: String,
        @str status: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, String>,
        source_ref: String,
        authority: KnowledgeAuthority,
        @str by: String,
        created_at_ms: i64,
        updated_at_ms: i64,
    }

    camel_def ClaimRecord {
        id: String,
        subject_id: String,
        predicate: Predicate,
        @opt object_entity_id: Option<String>,
        @str object_literal: String,
        slot_key: String,
        @str explanation: String,
        epistemic: EpistemicKind,
        confidence: ConfidenceLevel,
        @str blind_spots: String,
        source_ref: String,
        @str excerpt: String,
        authority: KnowledgeAuthority,
        @str by: String,
        @str valid_from: String,
        @str valid_to: String,
        recorded_at_ms: i64,
        @opt superseded_at_ms: Option<i64>,
        @opt superseded_by: Option<String>,
        @opt supersedes: Option<String>,
    }

    camel_def ContradictionRecord {
        id: String,
        kind: ContradictionKind,
        @str subject_id: String,
        headline: String,
        @str detail: String,
        @vec claim_ids: Vec<String>,
        @vec source_refs: Vec<String>,
        @flag resolved: bool,
        @str resolution: String,
        detected_at_ms: i64,
        @opt resolved_at_ms: Option<i64>,
        @str resolved_by: String,
    }

    camel_def RippleImpact {
        affected_entity_id: String,
        affected_name: String,
        via_predicate: Predicate,
        via_claim_id: String,
        source_entity_id: String,
        reason: String,
    }

    camel_def KnowledgeEventRecord {
        id: String,
        kind: UpdateEventKind,
        title: String,
        @str summary: String,
        source_ref: String,
        @str at_date: String,
        recorded_at_ms: i64,
        @str by: String,
        @nz32 concepts_touched: u32,
        @nz32 entities_touched: u32,
        @nz32 claims_added: u32,
        @nz32 claims_superseded: u32,
        @nz32 contradictions_flagged: u32,
    }

    // ── Verb Requests & Responses ──

    camel_def KnowledgeStatusResult {
        workspace: String,
        folder_path: String,
        concepts_count: u32,
        entities_count: u32,
        active_claims_count: u32,
        superseded_claims_count: u32,
        open_contradictions_count: u32,
        events_count: u32,
        updated_at_ms: i64,
    }

    camel_def RecallRequest {
        query: String,
        @opt max_bytes: Option<u32>,
        @opt as_of: Option<String>,
        @opt hops: Option<u8>,
        @opt sphere: Option<KnowledgeSphere>,
        @opt kind: Option<EntityKind>,
        @flag include_superseded: bool,
        #[serde(default = "crate::remote::wire::default_true")]
        include_subtext: bool,
    }

    camel_def RecallResult {
        query: String,
        @str as_of: String,
        dossier: String,
        @vec concepts: Vec<ConceptRecord>,
        @vec entities: Vec<EntityRecord>,
        @vec claims: Vec<ClaimRecord>,
        @vec contradictions: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
        elapsed_us: u64,
    }

    camel_def GraphRequest {
        entity: String,
        @opt hops: Option<u8>,
        @opt as_of: Option<String>,
        @flag include_superseded: bool,
        #[serde(default = "crate::remote::wire::default_true")]
        include_subtext: bool,
    }

    camel_def GraphNodeView {
        entity: EntityRecord,
        hop: u8,
    }

    camel_def GraphEdgeView {
        claim: ClaimRecord,
        direction: String,
    }

    camel_def GraphResult {
        center: EntityRecord,
        @vec nodes: Vec<GraphNodeView>,
        @vec edges: Vec<GraphEdgeView>,
        @vec contradictions: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
    }

    camel_def ReadBetweenLinesRequest {
        @opt entity: Option<String>,
        @opt sphere: Option<KnowledgeSphere>,
        @flag include_resolved: bool,
    }

    camel_def ReadBetweenLinesResult {
        @vec contradictions: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
        @vec subtext_claims: Vec<ClaimRecord>,
        summary: String,
    }

    camel_def DefineConceptRequest {
        pref_label: String,
        definition: String,
        @str scope_note: String,
        @vec alt_labels: Vec<String>,
        @def sphere: KnowledgeSphere,
        @vec broader: Vec<String>,
        @vec narrower: Vec<String>,
        @vec related: Vec<String>,
        source_ref: String,
        @str excerpt: String,
        @opt authority: Option<KnowledgeAuthority>,
    }

    camel_def DefineConceptResult {
        concept: ConceptRecord,
        @flag created: bool,
        @flag authority_conflict: bool,
        @opt contradiction: Option<ContradictionRecord>,
        @vec dirty_files: Vec<String>,
    }

    camel_def UpsertEntityRequest {
        canonical_name: String,
        kind: EntityKind,
        @def sphere: KnowledgeSphere,
        @vec aliases: Vec<String>,
        @str summary: String,
        @str status: String,
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        attributes: BTreeMap<String, String>,
        source_ref: String,
        @opt authority: Option<KnowledgeAuthority>,
    }

    camel_def UpsertEntityResult {
        entity: EntityRecord,
        @flag created: bool,
        @vec dirty_files: Vec<String>,
    }

    camel_def MergeEntitiesRequest {
        from_id: String,
        into_id: String,
        @str reason: String,
    }

    camel_def MergeEntitiesResult {
        merged_into: EntityRecord,
        retired_id: String,
        claims_rewired: u32,
        contradictions_rewired: u32,
        @vec removed_files: Vec<String>,
        @vec dirty_files: Vec<String>,
    }

    camel_def AssertClaimRequest {
        subject: String,
        predicate: Predicate,
        @opt object_entity: Option<String>,
        @str object_literal: String,
        @str slot_key: String,
        @str explanation: String,
        @def epistemic: EpistemicKind,
        @def confidence: ConfidenceLevel,
        @str blind_spots: String,
        source_ref: String,
        @str excerpt: String,
        @str valid_from: String,
        @opt authority: Option<KnowledgeAuthority>,
    }

    camel_def AssertClaimResult {
        claim: ClaimRecord,
        @flag replaced: bool,
        @opt superseded_claim_id: Option<String>,
        @flag authority_conflict: bool,
        @vec contradictions_flagged: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
        @vec dirty_files: Vec<String>,
    }

    camel_def SupersedeClaimRequest {
        claim_id: String,
        @str valid_to: String,
        @str reason: String,
        @opt replacement: Option<AssertClaimRequest>,
    }

    camel_def SupersedeClaimResult {
        superseded: ClaimRecord,
        @opt replacement: Option<ClaimRecord>,
        @vec contradictions_flagged: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
        @vec dirty_files: Vec<String>,
    }

    camel_def IngestUpdateRequest {
        @def kind: UpdateEventKind,
        title: String,
        @str summary: String,
        source_ref: String,
        @str at_date: String,
        @vec concepts: Vec<DefineConceptRequest>,
        @vec entities: Vec<UpsertEntityRequest>,
        @vec supersede: Vec<SupersedeClaimRequest>,
        @vec claims: Vec<AssertClaimRequest>,
    }

    camel_def IngestUpdateResult {
        event: KnowledgeEventRecord,
        concepts_touched: u32,
        entities_touched: u32,
        claims_added: u32,
        claims_superseded: u32,
        @vec contradictions_flagged: Vec<ContradictionRecord>,
        @vec ripples: Vec<RippleImpact>,
        @vec dirty_files: Vec<String>,
        elapsed_us: u64,
    }

    camel_def SyncDiskRequest {
        @flag rebuild_markdown: bool,
    }

    camel_def SyncDiskResult {
        concepts_promoted: u32,
        entities_promoted: u32,
        files_scanned: u32,
        @vec dirty_files: Vec<String>,
        elapsed_us: u64,
    }

    camel_def ConfirmRequest {
        @opt concept_id: Option<String>,
        @opt entity_id: Option<String>,
        @opt claim_id: Option<String>,
        @opt contradiction_id: Option<String>,
        @str resolution: String,
    }

    camel_def ConfirmResult {
        @opt concept: Option<ConceptRecord>,
        @opt entity: Option<EntityRecord>,
        @opt claim: Option<ClaimRecord>,
        @opt contradiction: Option<ContradictionRecord>,
        @vec dirty_files: Vec<String>,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controlled_enums_roundtrip_and_authority_order_holds() {
        assert!(KnowledgeAuthority::Person.may_overwrite(KnowledgeAuthority::LargeModel));
        assert!(KnowledgeAuthority::LargeModel.may_overwrite(KnowledgeAuthority::DecisionModel));
        assert!(!KnowledgeAuthority::LargeModel.may_overwrite(KnowledgeAuthority::Person));
        assert!(!KnowledgeAuthority::DecisionModel.may_overwrite(KnowledgeAuthority::LargeModel));

        for p in Predicate::ALL {
            let json = serde_json::to_string(&p).expect("serialize predicate");
            let parsed: Predicate = serde_json::from_str(&json).expect("deserialize predicate");
            assert_eq!(parsed, p);
            assert_eq!(Predicate::parse(p.as_str()), Some(p));
        }
        for s in KnowledgeSphere::ALL {
            assert_eq!(KnowledgeSphere::parse(s.as_str()), Some(s));
        }
        for k in EntityKind::ALL {
            assert_eq!(EntityKind::parse(k.as_str()), Some(k));
        }
        assert!(Predicate::StatusIs.is_single_valued());
        assert!(Predicate::Targets.is_single_valued());
        assert!(!Predicate::BlockedBy.is_single_valued());
        assert!(Predicate::DependsOn.propagates_ripple());
        assert!(Predicate::GuarantorFor.propagates_ripple());
    }
}
