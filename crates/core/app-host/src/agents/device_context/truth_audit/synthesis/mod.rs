//! Full profile handoff. A graph belongs to one audited input only.
use std::collections::BTreeSet;
use std::sync::OnceLock;

use super::super::{MAX_DISTILL_INPUT_BYTES, prompts::format_stage2_sort_block};
use super::DeterministicAudit;
use tilo_actions::remote::person_device_context::{
    AnalysisHold, DeviceContextSections, Stage2SortSummaryRecord, truncate_utf8,
};
use tilo_person_services::person_device_context::open_loops::scan_src_tokens;
use tilo_person_services::person_knowledge::synthesis::ProfileKnowledge;
pub(in crate::agents::device_context) use tilo_person_services::person_knowledge::synthesis::Tier1GraphSynthesisOutput;

pub(in crate::agents::device_context) const TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT: &str =
    include_str!("tier1.txt");

struct Snapshot {
    hash: blake3::Hash,
    sources: BTreeSet<String>,
    graph: ProfileKnowledge,
}

pub(in crate::agents::device_context) struct ProfileGraph<'a> {
    sections: &'a DeviceContextSections,
    audit: &'a DeterministicAudit,
    sort: &'a Stage2SortSummaryRecord,
    snapshot: OnceLock<Snapshot>,
}

impl<'a> ProfileGraph<'a> {
    pub(in crate::agents::device_context) fn new(
        sections: &'a DeviceContextSections,
        sort: &'a Stage2SortSummaryRecord,
        audit: &'a DeterministicAudit,
    ) -> Self {
        Self {
            sections,
            audit,
            sort,
            snapshot: OnceLock::new(),
        }
    }

    pub(in crate::agents::device_context) fn baseline(&self, evidence: &str) -> String {
        let snapshot = self.snapshot.get_or_init(|| {
            // The audit knows which IDs exist. An ID must also have survived
            // selection and the raw evidence limit on this specific request.
            let sources: BTreeSet<_> = scan_src_tokens(evidence)
                .into_iter()
                .filter(|id| self.audit.is_valid_ref(id))
                .collect();
            let graph =
                ProfileKnowledge::prepare(self.sections, self.sort, |id| sources.contains(id));
            Snapshot {
                hash: blake3::hash(evidence.as_bytes()),
                sources,
                graph,
            }
        });
        snapshot.graph.baseline()
    }

    pub(in crate::agents::device_context) fn input(&self, evidence: &str) -> String {
        let master = self.baseline(evidence);
        truncate_utf8(
            &format!("{evidence}{master}{}", format_stage2_sort_block(self.sort)),
            MAX_DISTILL_INPUT_BYTES + 160 * 1024,
        )
    }

    pub(in crate::agents::device_context) fn planning_input(
        self,
        evidence: &str,
        reply: Tier1GraphSynthesisOutput,
    ) -> Result<String, AnalysisHold> {
        let snapshot = self.snapshot.into_inner().ok_or(AnalysisHold::Incomplete)?;
        if snapshot.hash != blake3::hash(evidence.as_bytes()) {
            return Err(AnalysisHold::Changed);
        }
        let master = snapshot
            .graph
            .master(reply, &self.audit.conflicts, |explicit, text| {
                let mut ids = self.audit.extract_valid_refs(explicit, text);
                ids.retain(|id| snapshot.sources.contains(id));
                ids.sort();
                ids
            })
            .map_err(|_| AnalysisHold::Incomplete)?;
        // Unlike the structured arrays, free-form prose can still carry an
        // invented inline pointer. Never let it become a planning citation.
        if scan_src_tokens(&master)
            .iter()
            .any(|id| !snapshot.sources.contains(id))
        {
            return Err(AnalysisHold::Incomplete);
        }
        let input = format!("{evidence}{master}{}", format_stage2_sort_block(self.sort));
        if input.len() > MAX_DISTILL_INPUT_BYTES + 96 * 1024 {
            return Err(AnalysisHold::Incomplete);
        }
        Ok(input)
    }
}

#[cfg(test)]
mod tests;
