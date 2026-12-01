//! Restart-durable sub-agent supervision state: bounce budgets, dedup keys, and drift records.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tilo_lock::MutexRecover as _;

/// Maximum automated bounce/re-steer attempts per sub-agent before escalating to the person.
pub const MAX_BOUNCES: u32 = 2;
const STORE_FILE: &str = "supervision.json";
const MAX_KEPT_AGENTS: usize = 512;

/// Durable supervision record for one sub-agent.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentSupervision {
    pub bounces: u32,
    pub dedup_keys: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_drift: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<String>,
    pub updated_at_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct StoreDoc {
    agents: BTreeMap<String, AgentSupervision>,
}

/// Restart-durable supervision state persisted atomically per workspace.
pub struct SupervisionStore {
    root: PathBuf,
    writing: Mutex<()>,
}

impl SupervisionStore {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            writing: Mutex::default(),
        }
    }

    fn path_for(&self, workspace: &str) -> PathBuf {
        self.root.join(workspace).join(STORE_FILE)
    }

    fn read_doc(path: &Path) -> StoreDoc {
        let Ok(bytes) = std::fs::read(path) else {
            return StoreDoc::default();
        };
        serde_json::from_slice(&bytes).unwrap_or_else(|error| {
            tracing::warn!(%error, "supervision store unreadable; starting fresh");
            StoreDoc::default()
        })
    }

    fn mutate<R>(
        &self,
        workspace: &str,
        work: impl FnOnce(&mut StoreDoc) -> R,
    ) -> Result<R, String> {
        let _guard = self.writing.lock_recover();
        let path = self.path_for(workspace);
        let mut doc = Self::read_doc(&path);
        let result = work(&mut doc);
        while doc.agents.len() > MAX_KEPT_AGENTS {
            let Some(oldest) = doc
                .agents
                .iter()
                .min_by_key(|(_, v)| v.updated_at_ms)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            doc.agents.remove(&oldest);
        }
        let bytes = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
        tilo_files::native::atomic::write_private(&path, &bytes).map_err(|e| e.to_string())?;
        Ok(result)
    }

    #[must_use]
    pub fn record_of(&self, workspace: &str, agent: &str) -> AgentSupervision {
        let _guard = self.writing.lock_recover();
        Self::read_doc(&self.path_for(workspace))
            .agents
            .remove(agent)
            .unwrap_or_default()
    }

    /// Claim one bounce slot for `agent` if under [`MAX_BOUNCES`], returning `(allowed, new_count)`.
    pub fn try_bounce(
        &self,
        workspace: &str,
        agent: &str,
        dedup_key: &str,
    ) -> Result<(bool, u32), String> {
        let now = tilo_clock::unix_now_ms_i64();
        self.mutate(workspace, |doc| {
            let entry = doc.agents.entry(agent.to_owned()).or_default();
            if !dedup_key.is_empty() && entry.dedup_keys.iter().any(|k| k == dedup_key) {
                return (false, entry.bounces);
            }
            if entry.bounces >= MAX_BOUNCES {
                return (false, entry.bounces);
            }
            entry.bounces = entry.bounces.saturating_add(1);
            if !dedup_key.is_empty() {
                entry.dedup_keys.push(dedup_key.to_owned());
                let over = entry.dedup_keys.len().saturating_sub(16);
                entry.dedup_keys.drain(..over);
            }
            entry.updated_at_ms = now;
            (true, entry.bounces)
        })
    }

    /// Record the latest drift summary observed on `agent`.
    pub fn note_drift(&self, workspace: &str, agent: &str, summary: &str) -> Result<(), String> {
        let now = tilo_clock::unix_now_ms_i64();
        self.mutate(workspace, |doc| {
            let entry = doc.agents.entry(agent.to_owned()).or_default();
            entry.last_drift = Some(summary.to_owned());
            entry.updated_at_ms = now;
        })
    }

    /// Persist explicit acceptance criteria recorded by the starter of `agent`.
    pub fn set_acceptance(
        &self,
        workspace: &str,
        agent: &str,
        criteria: &str,
        started_by: &str,
    ) -> Result<(), String> {
        let now = tilo_clock::unix_now_ms_i64();
        self.mutate(workspace, |doc| {
            let entry = doc.agents.entry(agent.to_owned()).or_default();
            entry.acceptance = Some(criteria.to_owned());
            if !started_by.is_empty() {
                entry.started_by = Some(started_by.to_owned());
            }
            entry.updated_at_ms = now;
        })
    }

    /// Clear supervision state for `agent` (e.g. when dismissed or reset).
    pub fn clear(&self, workspace: &str, agent: &str) -> Result<(), String> {
        self.mutate(workspace, |doc| {
            doc.agents.remove(agent);
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounce_budget_and_dedup_persist_across_restarts() {
        let dir = tempfile::tempdir().unwrap();
        let store = SupervisionStore::new(dir.path().to_path_buf());
        assert_eq!(store.try_bounce("ws-1", "sub-1", "k1").unwrap(), (true, 1));
        assert_eq!(store.try_bounce("ws-1", "sub-1", "k1").unwrap(), (false, 1));
        assert_eq!(store.try_bounce("ws-1", "sub-1", "k2").unwrap(), (true, 2));
        assert_eq!(store.try_bounce("ws-1", "sub-1", "k3").unwrap(), (false, 2));

        store
            .note_drift("ws-1", "sub-1", "repeated tool failure")
            .unwrap();
        let reopened = SupervisionStore::new(dir.path().to_path_buf());
        let rec = reopened.record_of("ws-1", "sub-1");
        assert_eq!(rec.bounces, 2);
        assert_eq!(rec.last_drift.as_deref(), Some("repeated tool failure"));
    }
}
