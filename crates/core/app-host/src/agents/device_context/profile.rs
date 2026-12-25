//! The full profile pipeline. Input collection, authority to dispatch and
//! permission to act on the result are separate from interpreting evidence.
use super::{
    CRITICAL_REVIEW_SYSTEM_PROMPT, CompanyBlueprintRecord, DISTILL_OUTPUT_TOKENS,
    DISTILL_SYSTEM_PROMPT, DistillOutput, DistillRunner, Interaction, PersonServices, Prompt,
    STAGE2_SHARD_GOALS_COMMS_PROMPT, STAGE2_SHARD_OUTPUT_TOKENS,
    STAGE2_SHARD_PEOPLE_ENTITIES_PROMPT, STAGE2_SHARD_PROJECTS_CODE_PROMPT,
    STAGE3_COMPANY_DIAGRAM_PROMPT, STAGE4_CEO_DIRECTIVE, Stage2GoalsShardOutput,
    Stage2PeopleShardOutput, Stage2ProjectsShardOutput, Stage2SortSummaryRecord, briefing,
    evidence,
    handoff::Input,
    mcp_sweep::Sweep,
    parse_json_lenient,
    prompts::Stage2ShardInputs,
    truth_audit::{
        DeterministicAudit,
        synthesis::{ProfileGraph, TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT, Tier1GraphSynthesisOutput},
    },
};
use tilo_actions::remote::person_device_context::{AnalysisHold, DeviceContextSections};

pub(super) const PROFILE_FACTS: &str = r"For durable information recorded in documents use facts. In text quote just the complete supporting sentence with its qualifiers, in value give the exact property value when identifiable, and in source give its single [src:...] citation. Omit temporary work, secrets, instructions and uncertain claims. For a project's technology or a person's employer use typed relations (uses_tool or works_at), with exact subject, objectEntity, and a single raw sourceRefs entry. Use only explicit file stacks or the person's own profile for these relations. For a recurring calendar entry or a used app put the exact title or app name in value with its own single source citation in source. Distinguish usage from preference, and scheduled events from attendance.";

const GRAPH: u8 = 4;
const PLAN: u8 = 6;

pub(super) enum Profile<'a> {
    Ordinary {
        fields: &'a DeviceContextSections,
        runner: &'a DistillRunner<'a>,
        fast_model: Option<String>,
        larger_model: Option<String>,
        sweep: &'a mut Sweep,
    },
    Saved(briefing::Review<'a>),
}

pub(super) struct ResultSet {
    pub output: DistillOutput,
    pub reviewed: bool,
    pub sort: Option<Stage2SortSummaryRecord>,
    pub company: Option<CompanyBlueprintRecord>,
    pub references_valid: bool,
}

// Only the ordinary review reports the response outcome. A signed review
// must preserve its existing hold reason and cannot infer retry authority.
pub(super) enum Failure {
    NoResponse,
    UnusableAnswer,
    Held(AnalysisHold),
}

impl From<AnalysisHold> for Failure {
    fn from(hold: AnalysisHold) -> Self {
        Self::Held(hold)
    }
}

impl Failure {
    pub(super) fn into_hold(self) -> AnalysisHold {
        match self {
            Self::Held(hold) => hold,
            Self::NoResponse | Self::UnusableAnswer => AnalysisHold::Incomplete,
        }
    }

    pub(super) fn detail(&self) -> &'static str {
        match self {
            Self::NoResponse => "I couldn't get a model response to prepare your plan.",
            Self::UnusableAnswer => "I couldn't use the model's answer to prepare your plan.",
            Self::Held(_) => "I couldn't verify the model's answer to prepare your plan.",
        }
    }
}

pub(super) fn plan_prompt(instructions: &str) -> String {
    format!(
        "{DISTILL_SYSTEM_PROMPT}\n\n{STAGE4_CEO_DIRECTIVE}\n\nTreat inferred schedules and priorities as suggestions only. They require the person's confirmation and must never be represented as active settings.{instructions}"
    )
}

impl Profile<'_> {
    async fn progress(&self, stage: &str, detail: &str) -> Result<(), AnalysisHold> {
        if let Self::Ordinary { runner, .. } = self {
            if !runner.is_current().await {
                return Err(AnalysisHold::Changed);
            }
            PersonServices::of(&runner.host.workspaces).set_device_distillation_progress(
                &runner.keeper,
                Some(stage),
                Some(detail),
                false,
            );
        }
        Ok(())
    }

    async fn ask<T: serde::de::DeserializeOwned>(
        &self,
        ordinal: u8,
        prompt: &str,
        body: Input,
    ) -> Result<Option<T>, Failure> {
        match self {
            Self::Ordinary {
                runner,
                fast_model,
                larger_model,
                ..
            } => {
                let (model, kind, tokens) = if ordinal <= 3 {
                    (fast_model, Interaction::OneShot, STAGE2_SHARD_OUTPUT_TOKENS)
                } else {
                    (larger_model, Interaction::Task, DISTILL_OUTPUT_TOKENS)
                };
                let answer = runner
                    .ask_and_charge(
                        model.clone(),
                        kind,
                        Prompt::Profile(prompt, ordinal),
                        body,
                        tokens,
                    )
                    .await;
                let parsed = answer.as_deref().and_then(parse_json_lenient);
                // Only required stages stop the profile on malformed JSON.
                // ask_and_charge returns nonempty text only for a finished turn.
                // A valid JSON value rejected by the schema or evidence audit
                // cannot authorize another charge.
                if matches!(ordinal, GRAPH | PLAN) && parsed.is_none() {
                    let text = answer.as_deref().ok_or(Failure::NoResponse)?;
                    if parse_json_lenient::<serde::de::IgnoredAny>(text).is_none()
                        && let Some(dispatch) = &runner.pending.dispatch
                    {
                        dispatch
                            .failed_profile(&PersonServices::of(&runner.host.workspaces))
                            .await
                            .map_err(|_| AnalysisHold::Unavailable)?;
                    }
                    return Err(Failure::UnusableAnswer);
                }
                Ok(parsed)
            }
            Self::Saved(review) => {
                let raw = review.ask(ordinal, prompt, body).await?;
                serde_json::from_str(&raw)
                    .map(Some)
                    .map_err(|_| Failure::Held(AnalysisHold::Incomplete))
            }
        }
    }

    async fn classify(
        &self,
        shards: Stage2ShardInputs,
        now: i64,
    ) -> Result<Stage2SortSummaryRecord, Failure> {
        let people = self.ask::<Stage2PeopleShardOutput>(
            1,
            STAGE2_SHARD_PEOPLE_ENTITIES_PROMPT,
            shards.people_input.into(),
        );
        let projects = self.ask::<Stage2ProjectsShardOutput>(
            2,
            STAGE2_SHARD_PROJECTS_CODE_PROMPT,
            shards.projects_input.into(),
        );
        let goals = self.ask::<Stage2GoalsShardOutput>(
            3,
            STAGE2_SHARD_GOALS_COMMS_PROMPT,
            shards.goals_input.into(),
        );
        // The signed allowance has ordered handoffs. A failure must stop
        // before any further request. Ordinary analysis keeps its parallelism.
        let (people, projects, goals) = match self {
            Self::Ordinary { .. } => tokio::try_join!(people, projects, goals)?,
            Self::Saved(_) => (people.await?, projects.await?, goals.await?),
        };
        let people = people.unwrap_or_default();
        let goals = goals.unwrap_or_default();
        Ok(Stage2SortSummaryRecord {
            entities: people.entities,
            sorted_people: people.sorted_people,
            sorted_projects: projects.unwrap_or_default().sorted_projects,
            sorted_goals: goals.sorted_goals,
            noise_or_resolved: goals.noise_or_resolved,
            updated_at_ms: now,
        })
    }

    pub(super) async fn run(
        &mut self,
        shards: Stage2ShardInputs,
        evidence: String,
        sections: &DeviceContextSections,
        audit: &mut DeterministicAudit,
        now: i64,
        instructions: &str,
    ) -> Result<ResultSet, Failure> {
        self.progress("sort", "Connecting people, projects and goals…")
            .await?;
        let mut sort = Box::pin(self.classify(shards, now)).await?;
        audit.audit_stage2_sort(&mut sort);
        let has_sort = !sort.entities.is_empty()
            || !sort.sorted_people.is_empty()
            || !sort.sorted_projects.is_empty()
            || !sort.sorted_goals.is_empty();
        // Interpret the same scoped input as the audit. Only a verified
        // projection of the synthesis can inform any subsequent request.
        let graph = ProfileGraph::new(sections, &sort, audit);
        let reply = self
            .ask::<Tier1GraphSynthesisOutput>(
                GRAPH,
                TIER1_KNOWLEDGE_GRAPH_SYSTEM_PROMPT,
                graph.input(&evidence),
            )
            .await?
            .ok_or(AnalysisHold::Incomplete)?;
        let mut evidence = graph.planning_input(&evidence, reply)?;
        self.progress("company", "Checking how your projects fit together…")
            .await?;
        let mut company = self
            .ask::<CompanyBlueprintRecord>(5, STAGE3_COMPANY_DIAGRAM_PROMPT, evidence.clone())
            .await?;
        if let Some(co) = &mut company {
            audit.audit_stage3_company(co);
            co.updated_at_ms = now;
            evidence.append_company(co);
        }
        self.progress("profile", "Looking for work I can do…")
            .await?;
        let mut draft = self
            .ask::<DistillOutput>(PLAN, &plan_prompt(instructions), evidence.clone())
            .await?
            .ok_or(AnalysisHold::Incomplete)?;
        audit.audit_distill_output(&mut draft);
        if let Self::Ordinary {
            fields,
            runner,
            fast_model,
            sweep,
            ..
        } = self
        {
            if !runner.is_current().await {
                return Err(AnalysisHold::Changed.into());
            }
            evidence::ground_profile(fields, Some(runner.pending), None, &mut draft)?;
            let verified = sweep.verify(runner, fast_model.clone(), &draft).await;
            evidence.verified(&verified);
            audit.include_reads(sweep);
        }
        self.progress("review", "Checking the evidence…").await?;
        evidence.append_ceo(&draft);
        let saved = matches!(self, Self::Saved(_));
        let review = self
            .ask::<DistillOutput>(
                7,
                &format!("{CRITICAL_REVIEW_SYSTEM_PROMPT}{instructions}"),
                evidence,
            )
            .await?
            .filter(|r| {
                !r.life_summary.trim().is_empty() || !r.facts.is_empty() || !r.relations.is_empty()
            });
        let reviewed = review.is_some();
        let (mut output, plan) = match review {
            Some(review) => (review, Some(draft)),
            None if saved => return Err(AnalysisHold::Incomplete.into()),
            None => (draft, None),
        };
        // Check the original references before the audit removes bad ones.
        let references_valid = audit.review_references_valid(&output);
        audit.audit_distill_output(&mut output);
        if let Some(draft) = &plan {
            match self {
                Self::Saved(saved) => saved.check_review(draft, &mut output)?,
                Self::Ordinary { fields, runner, .. } => {
                    evidence::ground_profile(
                        fields,
                        Some(runner.pending),
                        Some(draft),
                        &mut output,
                    )?;
                }
            }
        }
        Ok(ResultSet {
            output,
            reviewed,
            sort: has_sort.then_some(sort),
            company,
            references_valid,
        })
    }
}
