//! Plan against the same text estimate and tiered prices as the answerer.
//! This is a preview only. The answerer still owns reservation and settlement.
use super::super::{DistillRunner, Interaction, handoff};
use super::Failure;
use tilo_actions::remote::person_device_context::AnalysisHold;
use tilo_person_services::model_answers::{
    ModelAnswerer, ProfileLimits, Spender, estimated_text_tokens,
};

pub(in crate::agents) fn remaining(
    model: &ModelAnswerer,
    payer: &Spender,
    prior: u64,
) -> Result<Option<u64>, AnalysisHold> {
    let Some(limit) = payer.limit_micros else {
        return Ok(None);
    };
    let used = model
        .try_spent_by(payer)
        .map_err(|_| AnalysisHold::Budget)?
        .max(prior);
    Ok(Some(
        limit
            .saturating_sub(used)
            .saturating_sub(model.reserved_by(payer)),
    ))
}

pub(super) struct Route {
    id: String,
    clock: usize,
    capacity: usize,
    output: u32,
    limits: Option<ProfileLimits>,
    pub available: Option<u64>,
}

impl Route {
    pub(super) async fn preview(
        runner: &DistillRunner<'_>,
        name: Option<String>,
        kind: Interaction,
        max: u32,
    ) -> Result<Self, Failure> {
        runner
            .with_model(name, kind, move |model, route, clock, payer, prior| {
                let limits = route.profile_limits;
                let (_, output, known) =
                    handoff::ordinary_output(&route, limits.map_or(max, |l| l.output));
                let capacity = limits.map_or_else(
                    || {
                        if known {
                            handoff::capacity(&route.linked.model, output, 0)
                        } else {
                            usize::MAX
                        }
                    },
                    |l| handoff::profile_capacity(l, 128, 0),
                );
                let available = remaining(&model, payer, prior);
                Some(Ok(available.map(|available| Self {
                    id: route.linked.model.id,
                    clock: clock.len().saturating_add(2),
                    capacity,
                    output,
                    limits,
                    available,
                })))
            })
            .await
            .and_then(Result::ok)
            .ok_or(Failure::NoResponse)?
            .map_err(Failure::Held)
    }

    // Keep room for generated handoffs on oversized inputs. Do not lose
    // raw rows that already fit with the known provider-specific overhead.
    pub(super) fn headroom(&self, room: usize, base: usize, known: usize) -> usize {
        let generated = (self.output as usize).saturating_mul(4).min(room / 4);
        if self.limits.is_some() && base.saturating_add(known) <= room {
            known
        } else {
            generated.max(known)
        }
    }

    pub(super) fn quote(&self, stage: u8, prompt: &str, body: usize) -> Quote {
        let system = prompt.len().saturating_add(self.clock);
        let mut room = self.capacity.saturating_sub(system);
        if self.limits.is_none() {
            room = room.min(if stage <= 3 {
                super::super::prompts::SHARD_CAP
            } else {
                handoff::stage_limit(stage)
            });
        }
        Quote {
            id: self.id.clone(),
            system,
            room,
            body: body.min(room),
            output: self.output,
            flexible: self.limits.is_some(),
        }
    }
}

#[derive(Clone)]
pub(in crate::agents::device_context) struct Quote {
    id: String,
    system: usize,
    pub room: usize,
    pub body: usize,
    pub output: u32,
    flexible: bool,
}

impl Quote {
    pub(super) fn flexible(&self) -> bool {
        self.flexible
    }
    pub(in crate::agents::device_context) fn saved(id: &str, bytes: u64, output: u32) -> Self {
        Self {
            id: id.to_owned(),
            system: 0,
            room: usize::MAX,
            body: usize::try_from(bytes).unwrap_or(usize::MAX),
            output,
            flexible: true,
        }
    }

    pub(in crate::agents::device_context) fn matches(
        &self,
        route: &tilo_person_services::model_answers::UploadRoute,
    ) -> bool {
        self.id == route.linked.model.id && self.flexible == route.profile_limits.is_some()
    }

    pub(in crate::agents::device_context) fn cost(&self, body: usize, output: u32) -> Option<u64> {
        let bytes = u64::try_from(body.saturating_add(self.system)).ok()?;
        tilo_model_gateway::pricing::estimated_max_cost_micros(
            &self.id,
            estimated_text_tokens(bytes),
            u64::from(output),
        )
    }
}

// Multiple ceilings (including explicit lower caps) share one allowance.
// Reprice entire calls, not just marginal tokens at the short-context rate.
pub(in crate::agents::device_context) fn allocate(
    calls: &mut [Quote],
    available: Option<u64>,
) -> Result<(), AnalysisHold> {
    if calls.iter().any(|q| q.cost(q.body, q.output).is_none()) {
        return Err(AnalysisHold::Budget);
    }
    let Some(available) = available else {
        return Ok(());
    };
    let fits = |limit: u32| {
        calls
            .iter()
            .try_fold(available, |left, c| {
                let output = if c.flexible {
                    limit.min(c.output)
                } else {
                    c.output
                };
                left.checked_sub(c.cost(c.body, output)?)
            })
            .is_some()
    };
    let mut high = calls
        .iter()
        .map(|q| q.output)
        .max()
        .ok_or(AnalysisHold::Incomplete)?;
    let mut low = 128;
    if high < low || !fits(low) {
        return Err(AnalysisHold::Budget);
    }
    while low < high {
        let middle = low.midpoint(high).saturating_add(1);
        if fits(middle) {
            low = middle;
        } else {
            high = middle.saturating_sub(1);
        }
    }
    for c in calls.iter_mut().filter(|c| c.flexible) {
        c.output = c.output.min(low);
    }
    Ok(())
}

// Price the first three together. Later stages can reuse unused allowance
// as earlier calls settle. A fixed-output provider may need serial calls.
pub(super) fn classifiers(
    calls: &mut [Quote],
    available: Option<u64>,
) -> Result<bool, AnalysisHold> {
    let mut allocated = calls.to_vec();
    if calls.iter().any(Quote::flexible) {
        allocate(&mut allocated, available)?;
    }
    let parallel = available.is_none_or(|cap| {
        allocated
            .iter()
            .take(3)
            .try_fold(cap, |left, c| {
                left.checked_sub(c.cost(c.body, c.output).unwrap_or_default())
            })
            .is_some()
    });
    for (c, a) in calls.iter_mut().zip(allocated).take(3) {
        c.output = a.output;
    }
    Ok(parallel)
}
