//! Persisted per-person initiative state (event id, daily cap, look log, seen cursor, proposals, drops).

use std::collections::{BTreeMap, VecDeque};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use tilo_actions::remote::person_initiative::{self, Look, LookEnded};
use tilo_agent_session::model::CallCause;
use tilo_lock::MutexRecover as _;
use tilo_person_services::PersonServices;
use tilo_person_services::model_answers::{Interaction, Spender};

use super::{Initiative, LookStepError, NAME, look, look_round_spender, proposals, screening};

const FILE: &str = "initiative.json";
pub(super) const LOOK_NOW_INSTALLATION: &str = "look-now";
pub(super) type Owner = (String, String);

/// An assistant replacement cannot inherit a person's earlier choice.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct ContextGrant {
    pub(super) assistant: tilo_actions::MemberId,
    pub(super) created_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct KeptLook {
    pub(super) look: Look,
    pub(super) day: String,
    pub(super) spent_before_micros: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Kept {
    pub(super) event: Option<String>,
    pub(super) day_limit_micros: Option<u64>,
    pub(super) looks: VecDeque<KeptLook>,
    pub(super) seen: look::Seen,
    pub(super) book: proposals::Book,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) context_suggestions: Option<ContextGrant>,
    pub(super) draft_seconds: u32,
    /// One pending change per busy task. The record holds only fingerprints.
    /// The source and observation stay in the person's sealed context.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub(super) after_work: BTreeMap<String, Deferred>,
    #[serde(default, skip_serializing_if = "screening::DropLog::is_empty")]
    pub(super) drops: screening::DropLog,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct Deferred {
    /// Only a correction needs the original upload to resolve its citations.
    pub(super) source: Option<String>,
    pub(super) observation: String,
    /// Only for a relevant source observed before the worker asked for the fact.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) question: Option<String>,
}

impl Kept {
    pub(super) fn day_limit(&self) -> u64 {
        self.day_limit_micros
            .unwrap_or(person_initiative::DEFAULT_DAY_LIMIT_MICROS)
    }

    pub(super) fn already_resting_on(&self, day: &str) -> bool {
        self.looks
            .back()
            .is_some_and(|last| last.look.ended == LookEnded::Resting && last.day == day)
    }

    pub(super) fn looked(&mut self, look: Look, day: &str, spent: u64) {
        if look.ended == LookEnded::Resting && self.already_resting_on(day) {
            return;
        }
        if let Some(last) = self.looks.back_mut()
            && last.look.ended == LookEnded::Told
            && last.day == day
        {
            last.look.cost_micros = spent.saturating_sub(last.spent_before_micros);
        }
        let again = self.looks.back().is_some_and(|last| {
            last.look.id == look.id
                || (look.ended == LookEnded::OverLimit
                    && last.look.ended == LookEnded::OverLimit
                    && last.day == day)
        });
        if again {
            self.looks.pop_back();
        }
        self.looks.push_back(KeptLook {
            look,
            day: day.to_owned(),
            spent_before_micros: spent,
        });
        while self.looks.len() > person_initiative::MAX_LOOKS {
            self.looks.pop_front();
        }
    }
}

impl Initiative {
    fn file(&self, owner: &Owner) -> PathBuf {
        self.inner.state.join(&owner.0).join(&owner.1).join(FILE)
    }

    fn read(&self, owner: &Owner) -> Kept {
        let Ok(bytes) = std::fs::read(self.file(owner)) else {
            return Kept::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!(workspace = %owner.0, %error, "initiative file unreadable; starting fresh");
            Kept::default()
        })
    }

    pub(super) fn kept(&self, owner: &Owner) -> Kept {
        self.inner
            .kept
            .lock_recover()
            .entry(owner.clone())
            .or_insert_with(|| self.read(owner))
            .clone()
    }

    pub(super) fn change<T>(
        &self,
        owner: &Owner,
        work: impl FnOnce(&mut Kept) -> T,
    ) -> Result<T, String> {
        let mut all = self.inner.kept.lock_recover();
        let kept = all.entry(owner.clone()).or_insert_with(|| self.read(owner));
        let mut changed = kept.clone();
        let answer = work(&mut changed);
        let bytes = serde_json::to_vec_pretty(&changed).map_err(|e| e.to_string())?;
        tilo_files::native::atomic::write_creating_parent_with_mode(
            &self.file(owner),
            &bytes,
            0o600,
        )
        .map_err(|e| e.to_string())?;
        *kept = changed;
        drop(all);
        Ok(answer)
    }

    fn look_match(
        &self,
        workspace: &str,
        person: &str,
        cause: &str,
    ) -> Option<(String, String, u64)> {
        person_of(person).ok()?;
        let owner = (workspace.to_owned(), person.to_owned());
        let kept = self.kept(&owner);
        let asked_by = |look_id: &str| {
            cause == look_id
                || cause == format!("cause:{person}:{look_id}")
                || cause.ends_with(&format!(":{look_id}"))
        };
        let handing = self.inner.handing.lock_recover().get(&owner).cloned();
        let look_id = handing.filter(|id| asked_by(id)).or_else(|| {
            kept.looks
                .iter()
                .rev()
                .find(|p| asked_by(&p.look.id))
                .map(|p| p.look.id.clone())
        })?;
        let event = kept
            .event
            .as_deref()
            .unwrap_or(LOOK_NOW_INSTALLATION)
            .to_owned();
        Some((event, look_id, kept.day_limit()))
    }

    #[must_use]
    pub fn day_of_turn(
        &self,
        workspace: &str,
        person: &str,
        cause: &str,
        day: &str,
    ) -> Option<Spender> {
        let (event, _, limit) = self.look_match(workspace, person, cause)?;
        Some(look_round_spender(workspace, &event, NAME, day, limit))
    }

    #[must_use]
    pub fn look_cause(&self, workspace: &str, person: &str, cause: &str) -> Option<CallCause> {
        let (_, look_id, _) = self.look_match(workspace, person, cause)?;
        Some(CallCause::look().with_id(look_id).with_name(NAME))
    }

    pub fn note_quiet(&self, workspace: &str, person: &str, cause: &str, cost_micros: u64) {
        let Some((_, look_id, _)) = self.look_match(workspace, person, cause) else {
            return;
        };
        let owner = (workspace.to_owned(), person.to_owned());
        if let Err(error) = self.change(&owner, |k| {
            if let Some(entry) = k.looks.iter_mut().rev().find(|e| e.look.id == look_id) {
                entry.look.ended = LookEnded::Quiet;
                if cost_micros > 0 {
                    entry.look.cost_micros = cost_micros;
                }
            }
        }) {
            tracing::warn!(%workspace, %error, "a quiet look outcome was not kept");
        }
    }

    pub(super) fn spent(&self, person: &[u8; 32], spender: &Spender) -> u64 {
        PersonServices::of(&self.inner.workspaces)
            .model_answerer_for(*person, Interaction::Task)
            .spent_by(spender)
    }
}

pub(super) fn person_of(person: &str) -> Result<[u8; 32], LookStepError> {
    hex::decode(person)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| {
            LookStepError::Refused("the look-round works for nobody this server knows".into())
        })
}
