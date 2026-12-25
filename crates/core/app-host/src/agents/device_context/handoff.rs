//! The full profile carries the same evidence through several model calls.
//! Only the generated JSON between stages is a projection. Keep raw sources,
//! the verified entity master and any subsequent verification verbatim.
use std::ops::{Deref, Range};

use serde_json::Value;
use tilo_actions::remote::person_device_context::AnalysisHold;
use tilo_person_services::model_answers::{
    ModelDescriptor, ProfileLimits, ProviderProtocol, UploadRoute,
};

use super::MAX_DISTILL_INPUT_BYTES;

// Legacy routes keep the original application ceilings.
pub(super) fn stage_limit(stage: u8) -> usize {
    let extra = match stage {
        5 => 96 * 1024,
        7 => 220 * 1024,
        _ => 160 * 1024,
    };
    MAX_DISTILL_INPUT_BYTES.saturating_add(extra)
}

/// Room for both messages after output and framing.
pub(super) fn input_tokens(model: &ModelDescriptor, output: u32) -> usize {
    let window = model
        .request_limits
        .as_ref()
        .and_then(|l| l.runtime_context_tokens)
        .or(model.context_window)
        .map_or_else(|| model.context_chars() / 3, |tokens| tokens as usize);
    window.saturating_sub(output as usize).saturating_sub(512)
}

/// Invert `estimated_text_tokens` (ceil(bytes / 4)) and count the complete
/// system message, including any route-specific suffix.
pub(super) fn capacity(model: &ModelDescriptor, output: u32, system: usize) -> usize {
    input_tokens(model, output)
        .saturating_mul(4)
        .saturating_sub(system)
}

// A verified route supplies both limits directly. Do not start from the
// generic context_chars preview: it already subtracts an output allowance.
pub(super) fn profile_capacity(limits: ProfileLimits, output: u32, system: usize) -> usize {
    let tokens = limits.input.min(limits.context.saturating_sub(output));
    (tokens.saturating_sub(512) as usize)
        .saturating_mul(4)
        .saturating_sub(system)
}

// A smaller configured context can be narrower than the provider's
// maximum answer. Account for each input first and fit the output once.
pub(super) fn profile_output(limits: ProfileLimits, bytes: u64) -> Result<u32, AnalysisHold> {
    let input = tilo_person_services::model_answers::estimated_text_tokens(bytes);
    let framed = u32::try_from(input)
        .ok()
        .and_then(|n| n.checked_add(512))
        .ok_or(AnalysisHold::Incomplete)?;
    let output = limits.output.min(limits.context.saturating_sub(framed));
    if framed > limits.input || output < 128 {
        return Err(AnalysisHold::Incomplete);
    }
    Ok(output)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Input {
    text: String,
    stages: Vec<Range<usize>>,
}

impl From<String> for Input {
    fn from(text: String) -> Self {
        Self {
            text,
            stages: Vec::new(),
        }
    }
}

impl Deref for Input {
    type Target = str;

    fn deref(&self) -> &str {
        &self.text
    }
}

impl Input {
    pub(super) fn verified(&mut self, text: &str) {
        self.text.push_str(text);
    }

    pub(super) fn stage(&mut self, heading: &str, data: &impl serde::Serialize) {
        self.text.push_str(heading);
        let start = self.text.len();
        self.text
            .push_str(&serde_json::to_string_pretty(data).unwrap_or_else(|_| "{}".to_owned()));
        self.stages.push(start..self.text.len());
        self.text.push('\n');
    }

    pub(super) fn ordinary(
        self,
        stage: Option<u8>,
        route: &UploadRoute,
        max_output: u32,
        system: usize,
    ) -> Option<(String, u32)> {
        let (requested, output, known) = ordinary_output(route, max_output);
        let Some(stage) = stage else {
            return Some((self.text, requested));
        };
        if let Some(limits) = route.profile_limits {
            let text = self
                .fit_window(profile_capacity(limits, 128, system))
                .ok()?;
            let bytes = u64::try_from(text.len().checked_add(system)?).ok()?;
            return Some((text, output.min(profile_output(limits, bytes).ok()?)));
        }
        let allowance = if known {
            capacity(&route.linked.model, output, system)
        } else {
            usize::MAX
        };
        Some((self.fit(stage, allowance).ok()?, requested))
    }

    pub(super) fn fit(self, stage: u8, allowance: usize) -> Result<String, AnalysisHold> {
        self.fit_window(allowance.min(stage_limit(stage)))
    }

    pub(super) fn fit_window(self, allowance: usize) -> Result<String, AnalysisHold> {
        if self.len() <= allowance {
            return Ok(self.text);
        }
        // Only ranges recorded by stage() are JSON. Neither a forged heading
        // in a note nor a verification result can change these boundaries.
        let mut blocks = self
            .stages
            .iter()
            .map(|range| {
                serde_json::from_str::<Value>(
                    self.text
                        .get(range.clone())
                        .ok_or(AnalysisHold::Incomplete)?,
                )
                .map_err(|_| AnalysisHold::Incomplete)
            })
            .collect::<Result<Vec<_>, _>>()?;
        for pass in [compact, omit_quotes, omit_narrative] {
            let mut out = String::new();
            let mut start = 0;
            for (range, value) in self.stages.iter().zip(&mut blocks) {
                pass(value);
                out.push_str(
                    self.text
                        .get(start..range.start)
                        .ok_or(AnalysisHold::Incomplete)?,
                );
                out.push_str(&value.to_string());
                start = range.end;
            }
            out.push_str(self.text.get(start..).ok_or(AnalysisHold::Incomplete)?);
            if out.len() <= allowance {
                return Ok(out);
            }
        }
        Err(AnalysisHold::Incomplete)
    }
}

fn compact(value: &mut Value) {
    match value {
        Value::Array(rows) => rows.iter_mut().for_each(compact),
        Value::Object(fields) => {
            fields.values_mut().for_each(compact);
            fields.retain(|_, v| {
                !v.is_null()
                    && v.as_str() != Some("")
                    && !v.as_array().is_some_and(Vec::is_empty)
                    && !v.as_object().is_some_and(serde_json::Map::is_empty)
            });
        }
        _ => {}
    }
}

// Referenced classifications and company rows still carry their claims,
// provenance and pointers into the complete raw evidence. Never thin the
// reviewed facts, source conflicts, relations or action decisions.
fn omit_quotes(value: &mut Value) {
    for name in [
        "entities",
        "sortedPeople",
        "sortedGoals",
        "companyGoals",
        "orgMembers",
        "operatingWorkflows",
        "orgGaps",
        "proposedAgents",
    ] {
        if let Some(rows) = value.get_mut(name).and_then(Value::as_array_mut) {
            for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                if row
                    .get("sourceRefs")
                    .and_then(Value::as_array)
                    .is_some_and(|ids| !ids.is_empty())
                {
                    row.remove("evidence");
                }
            }
        }
    }
}

fn omit_narrative(value: &mut Value) {
    if let Some(fields) = value.as_object_mut() {
        fields.remove("sayVsDoAudit");
        fields.remove("setupQuestions");
        for group in ["entities", "sortedProjects"] {
            if let Some(rows) = fields.get_mut(group).and_then(Value::as_array_mut) {
                for row in rows.iter_mut().filter_map(Value::as_object_mut) {
                    row.remove("summary");
                    row.remove("reason");
                }
            }
        }
    }
}

pub(super) fn ordinary_output(route: &UploadRoute, max_output: u32) -> (u32, u32, bool) {
    let linked = &route.linked;
    let hosted = route.output_limit;
    if let Some(limits) = route.profile_limits {
        let output = max_output
            .min(limits.output)
            .min(hosted.unwrap_or(u32::MAX));
        return (output, output, true);
    }
    let model = &linked.model;
    let fallback = if linked.protocol == ProviderProtocol::Anthropic {
        64_000
    } else {
        128_000
    };
    let requested = max_output
        .min(model.max_output_tokens.unwrap_or(fallback))
        .max(1);
    let limits = model.request_limits.as_ref();
    let output = requested
        .min(hosted.unwrap_or(u32::MAX))
        .min(limits.map_or(u32::MAX, |l| l.max_output_tokens));
    // A legacy provider may supply neither a window nor a hosted cap.
    // Its requested output alone can exceed the fallback window.
    let known = model.context_window.is_some()
        || hosted.is_some()
        || limits.is_some_and(|l| l.runtime_context_tokens.is_some());
    (requested, output, known)
}
