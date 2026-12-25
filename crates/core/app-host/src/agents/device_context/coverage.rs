//! Whole-source selection for the ordinary profile. Signed saved copies
//! already have a separate, verified projection. Neither changes the upload.
use super::{
    DISTILL_OUTPUT_TOKENS, DistillRunner, Interaction, STAGE2_SHARD_OUTPUT_TOKENS,
    Stage2SortSummaryRecord,
    profile::{Failure, plan_prompt},
    prompts::{self, Stage2ShardInputs},
    truth_audit::{
        DeterministicAudit,
        synthesis::{ProfileGraph, TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT},
    },
};
use prices::Route;
pub(super) use rows::Block;
use std::collections::HashSet;
use tilo_actions::remote::person_device_context::AnalysisHold;
pub(super) mod prices;
mod rows;

pub(super) struct Plan {
    pub calls: Vec<prices::Quote>,
    pub parallel: bool,
    pub partial: bool,
    raw_limit: usize,
    extra: [usize; 4],
}

fn conflicts(audit: &DeterministicAudit) -> HashSet<&str> {
    audit
        .conflicts
        .iter()
        .flat_map(|c| [c.source_ref_a.as_str(), c.source_ref_b.as_str()])
        .collect()
}

fn priority(sort: &Stage2SortSummaryRecord) -> HashSet<&str> {
    sort.entities
        .iter()
        .map(|e| &e.source_refs)
        .chain(sort.sorted_people.iter().map(|e| &e.source_refs))
        .chain(sort.sorted_projects.iter().map(|e| &e.source_refs))
        .chain(sort.sorted_goals.iter().map(|e| &e.source_refs))
        .flatten()
        .map(String::as_str)
        .collect()
}

pub(super) struct Request<'a> {
    pub shards: &'a mut Stage2ShardInputs,
    pub base: &'a Block,
    pub audit: &'a DeterministicAudit,
    pub instructions: &'a str,
    pub observed: i64,
}

impl Request<'_> {
    pub(super) async fn prepare(
        mut self,
        runner: &DistillRunner<'_>,
        fast: Option<String>,
        large: Option<String>,
    ) -> Result<Plan, Failure> {
        let fast = Route::preview(
            runner,
            fast,
            Interaction::OneShot,
            STAGE2_SHARD_OUTPUT_TOKENS,
        )
        .await?;
        let large = Route::preview(runner, large, Interaction::Task, DISTILL_OUTPUT_TOKENS).await?;
        let sections = &runner.pending.sections;
        let empty = Stage2SortSummaryRecord {
            updated_at_ms: self.observed,
            ..Default::default()
        };
        let baseline =
            ProfileGraph::new(sections, &empty, self.audit).baseline(&self.shards.people_input);
        let people = self
            .shards
            .people_input
            .len()
            .saturating_add(baseline.len());
        let ledger = self.audit.format_prompt_ledger().len();
        let extra = super::profile::stage_sizes(
            &ProfileGraph::new(sections, &empty, self.audit),
            self.base,
        )
        .map(|size| size.saturating_sub(self.base.len()));
        let base = self.base.len().saturating_add(ledger);
        let [graph, company, draft, review] = extra.map(|size| base.saturating_add(size));
        let mut calls = vec![
            fast.quote(1, prompts::STAGE2_SHARD_PEOPLE_ENTITIES_PROMPT, people),
            fast.quote(
                2,
                prompts::STAGE2_SHARD_PROJECTS_CODE_PROMPT,
                self.shards.projects_input.len(),
            ),
            fast.quote(
                3,
                prompts::STAGE2_SHARD_GOALS_COMMS_PROMPT,
                self.shards.goals_input.len(),
            ),
            large.quote(4, TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT, graph),
            large.quote(5, prompts::STAGE3_COMPANY_DIAGRAM_PROMPT, company),
            large.quote(6, &plan_prompt(self.instructions), draft),
            large.quote(
                7,
                &format!(
                    "{}{}",
                    prompts::CRITICAL_REVIEW_SYSTEM_PROMPT,
                    self.instructions
                ),
                review,
            ),
        ];
        let available = match (fast.available, large.available) {
            (Some(f), Some(l)) => Some(f.min(l)),
            (None, None) => None,
            _ => return Err(AnalysisHold::Changed.into()),
        };
        let limit = body_limit(&calls, available)?;
        let audit = self.audit;
        let required = conflicts(audit);
        let partial = self.fit_shards(runner, &mut calls, limit, &required, &baseline, &empty)?;
        let room = calls
            .iter()
            .skip(3)
            .map(|q| q.room)
            .min()
            .ok_or(Failure::Capacity)?
            .min(limit);
        let known = extra.into_iter().max().unwrap_or_default();
        let generated = large.headroom(room, base, known);
        let raw_limit = room.saturating_sub(generated).saturating_sub(ledger);
        if self.base.len() > raw_limit {
            self.base.select(raw_limit, &required, &HashSet::new())?;
        }
        for (q, size) in calls.iter_mut().skip(3).zip(extra) {
            q.body = q
                .body
                .min(raw_limit.saturating_add(ledger).saturating_add(size));
        }
        let parallel = prices::classifiers(&mut calls, available)?;
        Ok(Plan {
            calls,
            parallel,
            partial,
            raw_limit,
            extra,
        })
    }

    fn fit_shards(
        &mut self,
        runner: &DistillRunner<'_>,
        calls: &mut [prices::Quote],
        limit: usize,
        required: &HashSet<&str>,
        baseline: &str,
        empty: &Stage2SortSummaryRecord,
    ) -> Result<bool, Failure> {
        let mut partial = false;
        for (i, (block, quote)) in [
            &mut self.shards.people_input,
            &mut self.shards.projects_input,
            &mut self.shards.goals_input,
        ]
        .into_iter()
        .zip(calls)
        .enumerate()
        {
            let room = quote.room.min(limit);
            let allowance = if i == 0 {
                room.saturating_sub(baseline.len())
            } else {
                room
            };
            let mut selected = block.select(allowance, required, &HashSet::new())?;
            if i == 0 {
                if selected.partial {
                    let mut visible = self.audit.clone();
                    visible.exclude(&selected.omitted);
                    let master = ProfileGraph::new(&runner.pending.sections, empty, &visible)
                        .baseline(&selected.text);
                    selected.text.push_str(&master);
                } else {
                    selected.text.push_str(baseline);
                }
            }
            if selected.text.len() > room {
                return Err(Failure::Capacity);
            }
            partial |= selected.partial;
            *self.shards.omitted.0.get_mut(i).ok_or(Failure::Capacity)? = selected.omitted;
            quote.body = selected.text.len();
            *block = Block::from(selected.text);
        }
        Ok(partial)
    }
}

#[derive(Default)]
pub(super) struct Omitted([HashSet<String>; 3]);

impl Omitted {
    pub(super) fn restrict(&self, sort: &mut Stage2SortSummaryRecord) {
        // A guessed pointer to another slot cannot win priority or become
        // verified through a different shard containing the omitted row.
        let [people, projects, goals] = &self.0;
        let visible = |refs: &[String], missing: &HashSet<String>| {
            refs.iter().all(|id| !missing.contains(id))
        };
        sort.entities.retain(|e| visible(&e.source_refs, people));
        sort.sorted_people
            .retain(|e| visible(&e.source_refs, people));
        sort.sorted_projects
            .retain(|e| visible(&e.source_refs, projects));
        sort.sorted_goals.retain(|e| visible(&e.source_refs, goals));
    }
}

// Apply the original application limits to the saved projection before
// appending the inventory and the People master. Keep complete source rows
// and use the same visibility rules as ordinary classification.
pub(super) fn bound_saved(
    raw: &mut Block,
    shards: &mut Stage2ShardInputs,
    audit: &mut DeterministicAudit,
) -> Result<(), Failure> {
    let required = conflicts(audit);
    let fit = |block: &mut Block, limit: usize, omitted: &mut HashSet<String>| {
        if block.len() > limit {
            let selected = block.select(limit, &required, &HashSet::new())?;
            *block = Block::from(selected.text);
            *omitted = selected.omitted;
        }
        Ok::<_, Failure>(())
    };
    for (block, omitted) in [
        &mut shards.people_input,
        &mut shards.projects_input,
        &mut shards.goals_input,
    ]
    .into_iter()
    .zip(&mut shards.omitted.0)
    {
        fit(block, prompts::SHARD_CAP, omitted)?;
    }
    let mut missing = HashSet::new();
    fit(raw, super::MAX_DISTILL_INPUT_BYTES, &mut missing)?;
    audit.exclude(&missing);
    Ok(())
}

impl Plan {
    pub(super) fn evidence(
        &mut self,
        base: &Block,
        sort: &mut Stage2SortSummaryRecord,
        audit: &mut DeterministicAudit,
    ) -> Result<String, Failure> {
        let mut selected = base.select(self.raw_limit, &conflicts(audit), &priority(sort))?;
        self.partial |= selected.partial;
        if !selected.omitted.is_empty() {
            audit.exclude(&selected.omitted);
            // Do not turn a classified but missing passage into provenance.
            audit.audit_stage2_sort(sort);
        }
        selected.text.push_str(&audit.format_prompt_ledger());
        for (q, size) in self.calls.iter_mut().skip(3).zip(self.extra) {
            q.body = selected.text.len().saturating_add(size);
        }
        Ok(selected.text)
    }
}

// Price each copy, preserving short shards and redistributing room to longer
// ones. For fixed legacy outputs only one sequential reservation is needed.
fn body_limit(calls: &[prices::Quote], available: Option<u64>) -> Result<usize, Failure> {
    let mut high = calls
        .iter()
        .map(|c| c.room)
        .max()
        .ok_or(Failure::Capacity)?;
    let Some(available) = available else {
        return Ok(high);
    };
    if calls.iter().any(|q| q.cost(0, 0).is_none()) {
        return Ok(high);
    }
    let fits = |bytes: usize, constrained: bool| {
        let mut largest = 0;
        let mut left = available;
        for q in calls {
            let input = q.cost(q.body.min(bytes), 0).unwrap_or(u64::MAX);
            let total = q.cost(q.body.min(bytes), q.output).unwrap_or(u64::MAX);
            largest = largest.max(total.saturating_sub(input));
            let Some(after) = left.checked_sub(input) else {
                return false;
            };
            left = after;
        }
        // If a verified ceiling is itself larger than the daily allowance,
        // share the budget between input and output instead of pricing the
        // full response as if it were compulsory.
        if constrained {
            largest = largest.min(available / 2);
        }
        left >= largest
    };
    let flexible = calls.iter().all(prices::Quote::flexible);
    if flexible {
        let mut full = calls.to_vec();
        if prices::allocate(&mut full, Some(available)).is_ok() {
            return Ok(high);
        }
    }
    if fits(high, flexible) {
        return Ok(high);
    }
    let mut low = 0;
    while low < high {
        let middle = low.midpoint(high).saturating_add(1);
        if fits(middle, flexible) {
            low = middle;
        } else {
            high = middle.saturating_sub(1);
        }
    }
    if low == 0 {
        return Err(AnalysisHold::Budget.into());
    }
    Ok(low)
}

#[cfg(test)]
mod tests;
