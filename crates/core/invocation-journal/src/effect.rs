//! Inert terminal preparation in the existing private invocation journal.
use super::{
    Durable, DurableInvocation, Injected, InvocationJournal, InvocationKey, InvocationOwner,
    InvocationUpdate,
};
use serde::{Deserialize, Serialize};

const MAX_UPDATE: usize = 256 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedEffect {
    version: u8,
    #[serde(deserialize_with = "terminal_update")]
    pub update: InvocationUpdate,
    workspace: String,
    invocation: uuid::Uuid,
    redacted: Vec<u8>,
}

fn terminal_update<'de, D: serde::Deserializer<'de>>(d: D) -> Result<InvocationUpdate, D::Error> {
    use serde::de::Error;
    let raw = super::RawUpdate::deserialize(d)?;
    raw.check_duplicates().map_err(D::Error::custom)?;
    let update: InvocationUpdate =
        serde_json::from_value(raw.value.clone()).map_err(D::Error::custom)?;
    if !update.is_terminal()
        || serde_json::to_value(&update).map_err(D::Error::custom)? != raw.value
    {
        return Err(D::Error::custom("noncanonical prepared terminal update"));
    }
    Ok(update)
}

impl PreparedEffect {
    /// Before a device-local effect is committed, bind the exact terminal its owner accepted
    /// without keeping the result. This comparison value lives only in the prepared copy.
    /// The final answer always comes from `device_status`, including after reconciliation.
    fn private_terminal(update: &InvocationUpdate) -> Result<InvocationUpdate, String> {
        let value = serde_json::to_value(update).map_err(|_| "prepared update encoding")?;
        let mut hash = blake3::Hasher::new_derive_key("tilo device-local prepared terminal v1");
        let mut length = 0_usize;
        tilo_canonical_json::write_bytes(&value, |bytes| {
            hash.update(bytes);
            length = length.saturating_add(bytes.len());
        });
        if length > MAX_UPDATE {
            return Err("prepared effect exceeds the update limit".to_owned());
        }
        let digest = format!("tilo.prepared:{}", hash.finalize().to_hex());
        let mut status = super::device_status(update);
        match &mut status {
            InvocationUpdate::Succeeded { output, .. } => output.value = Some(digest.into()),
            InvocationUpdate::Failed { error, .. } => error.details = Some(digest.into()),
            InvocationUpdate::Cancelled { message, .. } => *message = Some(digest),
            _ => return Err("prepared effect is not terminal".to_owned()),
        }
        Ok(status)
    }

    pub(super) fn matches(
        &self,
        intent: &serde_json::Value,
        update: &InvocationUpdate,
    ) -> Result<bool, String> {
        if super::device_only(intent) {
            return Ok(self.update == Self::private_terminal(update)?);
        }
        Ok(self.update == *update)
    }

    pub fn new(
        update: InvocationUpdate,
        workspace: &str,
        invocation: uuid::Uuid,
        redacted: &[u8],
    ) -> Self {
        Self {
            version: 1,
            update,
            workspace: workspace.to_owned(),
            invocation,
            redacted: redacted.to_vec(),
        }
    }

    /// The workspace the receipt is recorded in, and its exact bytes.
    #[cfg(any(test, feature = "test-support"))]
    pub fn receipt(&self) -> (&str, &[u8]) {
        (&self.workspace, &self.redacted)
    }

    pub fn validate(&self, record: &DurableInvocation) -> Result<(), String> {
        if self.version != 1
            || self.workspace != record.key.workspace
            || self.invocation != record.key.invocation.0
            || self.invocation.is_nil()
            || self.update.invocation() != record.key.invocation
            || !self.update.is_terminal()
            || self.redacted.len() > 16 * 1024
            || serde_json::to_vec(&self.update)
                .map_err(|_| "prepared update encoding")?
                .len()
                > MAX_UPDATE
            || record.intent.get("operation_kind")
                != Some(
                    &serde_json::to_value(tilo_actions::OperationKind::Effect)
                        .map_err(|_| "prepared operation encoding")?,
                )
        {
            return Err("prepared effect identity, kind or bounds invalid".into());
        }
        let receipt: tilo_actions::receipt::WorkspaceEffectReceipt =
            serde_json::from_slice(&self.redacted).map_err(|_| "prepared receipt invalid")?;
        let owner_actor = match &record.key.owner {
            InvocationOwner::Local { actor } => Some(actor.clone()),
            InvocationOwner::Certified { root, .. }
            | InvocationOwner::ConnectionProgram { root, .. }
            | InvocationOwner::AuthenticatedLocal {
                root, agent: None, ..
            } => Some(
                tilo_actions::MemberId::person(tilo_broker_core::actor::person_id_for_root(*root))
                    .into(),
            ),
            InvocationOwner::AuthenticatedLocal {
                root,
                agent: Some(agent),
                ..
            } => Some(
                tilo_actions::MemberId::agent(
                    agent.clone(),
                    tilo_broker_core::actor::person_id_for_root(*root),
                )
                .into(),
            ),
        };
        let context: tilo_actions::ActionContext =
            serde_json::from_value(record.intent.get("context").cloned().unwrap_or_default())
                .map_err(|_| "prepared context invalid")?;
        let status = tilo_actions::EffectReceiptStatus::from_terminal(&self.update)
            .ok_or("prepared effect is not terminal")?;
        let expected = tilo_actions::receipt::WorkspaceEffectReceipt::redacted(
            record.key.invocation,
            &receipt.actor,
            context,
            status,
            tilo_clock::unix_now_i64(),
        );
        let actor =
            serde_json::to_value(&receipt.actor).map_err(|_| "prepared receipt actor encoding")?;
        // completed_at belongs to the original preparation, never recovery time.
        if receipt.invocation != expected.invocation
            || owner_actor.is_some_and(|actor| actor != receipt.actor)
            || record.intent.get("actor") != Some(&actor)
            || receipt.context != expected.context
            || receipt.status != expected.status
            || !tilo_actions::receipt::actor_is_bounded(&receipt.actor)
            || receipt.completed_at < 0
            || serde_json::to_vec(&receipt).map_err(|_| "prepared receipt encoding")?
                != self.redacted
            || (record.update.is_terminal() && record.update != self.update)
        {
            return Err("prepared effect payload differs from admitted terminal".into());
        }
        Ok(())
    }
}

impl InvocationJournal {
    /// [`Self::stage_prepared_effect`], waiting for the write here.
    #[cfg(any(test, feature = "test-support"))]
    pub fn prepare_effect(
        &mut self,
        key: &InvocationKey,
        update: InvocationUpdate,
        workspace: &str,
        invocation: uuid::Uuid,
        redacted: &[u8],
    ) -> Result<PreparedEffect, String> {
        let at = self.position(key).ok_or("unknown prepared invocation")?;
        let started = self.snapshot.records.get(at).cloned();
        let (prepared, durable) =
            self.stage_prepared_effect(key, update, workspace, invocation, redacted)?;
        let started = started.ok_or("unknown prepared invocation")?;
        self.settle(at, &started, durable)?;
        Ok(prepared)
    }

    /// [`Self::stage_finished_effect`], waiting for the write here.
    #[cfg(any(test, feature = "test-support"))]
    pub fn finish_effect(
        &mut self,
        key: &InvocationKey,
        prepared: &PreparedEffect,
    ) -> Result<DurableInvocation, String> {
        let at = self.position(key).ok_or("unknown prepared invocation")?;
        let started = self.snapshot.records.get(at).cloned();
        let (record, durable) = self.stage_finished_effect(key, prepared)?;
        let started = started.ok_or("unknown prepared invocation")?;
        self.settle(at, &started, durable)?;
        Ok(record)
    }

    /// The prepared effect, durable once the returned write resolves.
    pub fn stage_prepared_effect(
        &mut self,
        key: &InvocationKey,
        update: InvocationUpdate,
        workspace: &str,
        invocation: uuid::Uuid,
        redacted: &[u8],
    ) -> Result<(PreparedEffect, Durable), String> {
        self.ready()?;
        let (at, record) = self
            .document_mut(key)
            .map_err(|_| "unknown prepared invocation")?;
        let update = if super::device_only(&record.intent) {
            PreparedEffect::private_terminal(&update)?
        } else {
            update
        };
        let prepared = PreparedEffect::new(update, workspace, invocation, redacted);
        prepared.validate(record)?;
        if let Some(previous) = &record.prepared_effect {
            if previous != &prepared {
                return Err("prepared terminal receipt changed".into());
            }
            let previous = previous.clone();
            return Ok((previous, self.in_flight(&key.invocation)));
        }
        if record.update.is_terminal() || record.uncertain {
            return Err("cannot prepare a retired invocation".into());
        }
        record.prepared_effect = Some(prepared.clone());
        let durable = self.commit(at, Injected::default())?;
        Ok((prepared, durable))
    }

    /// The prepared effect's terminal, durable once the returned write
    /// resolves; the record as that write makes it.
    #[cfg(any(test, feature = "test-support"))]
    pub fn stage_finished_effect(
        &mut self,
        key: &InvocationKey,
        prepared: &PreparedEffect,
    ) -> Result<(DurableInvocation, Durable), String> {
        self.ready()?;
        let (at, record) = self
            .document_mut(key)
            .map_err(|_| "unknown prepared invocation")?;
        if record.prepared_effect.as_ref() != Some(prepared) {
            return Err("prepared effect reconciliation changed".into());
        }
        prepared.validate(record)?;
        if record.update.is_terminal() && !record.uncertain {
            let record = record.clone();
            return Ok((record, self.in_flight(&key.invocation)));
        }
        if super::device_only(&record.intent) {
            record.update = super::device_status(&prepared.update);
            if let Some(completed) = &mut record.prepared_effect {
                completed.update.clone_from(&record.update);
            }
        } else {
            record.update.clone_from(&prepared.update);
        }
        record.uncertain = false;
        let durable = self.commit(at, Injected::default())?;
        let record = self
            .snapshot
            .records
            .get(at)
            .cloned()
            .ok_or("prepared invocation disappeared")?;
        Ok((record, durable))
    }
}
