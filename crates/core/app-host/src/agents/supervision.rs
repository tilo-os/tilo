//! Sub-agent supervision: durable bounce budgets, acceptance briefs, drift detection, and workspace skills.

pub mod acceptance;
pub mod brief;
pub mod drift;
pub mod workspace_skills;

use std::path::PathBuf;
use std::sync::Arc;

pub use acceptance::{AgentSupervision, MAX_BOUNCES, SupervisionStore};
pub use brief::{AcceptanceBrief, acceptance_brief};
pub use drift::{DriftSignal, DriftWatch};
pub use workspace_skills::WorkspaceSkills;

/// Shared supervision coordinator attached to [`super::ServerAgents`].
#[derive(Clone)]
pub struct Supervision {
    store: Arc<SupervisionStore>,
    workspace_skills: Arc<WorkspaceSkills>,
}

impl Supervision {
    #[must_use]
    pub fn open(state_root: PathBuf) -> Self {
        Self {
            store: Arc::new(SupervisionStore::new(state_root.clone())),
            workspace_skills: Arc::new(WorkspaceSkills::new(state_root)),
        }
    }

    #[must_use]
    pub fn store(&self) -> &SupervisionStore {
        &self.store
    }

    #[must_use]
    pub fn workspace_skills(&self) -> &WorkspaceSkills {
        &self.workspace_skills
    }

    /// Build a structured acceptance brief for a sub-agent, incorporating workspace skill names.
    #[must_use]
    pub fn brief_for(&self, workspace: &str, job: &str, role: &str) -> AcceptanceBrief {
        let names = self.workspace_skills.names(workspace);
        acceptance_brief(job, role, &names)
    }

    /// Check and consume one automated bounce budget slot for `agent`.
    pub fn try_bounce(
        &self,
        workspace: &str,
        agent: &str,
        dedup_key: &str,
    ) -> Result<(bool, u32), String> {
        self.store.try_bounce(workspace, agent, dedup_key)
    }

    /// Record a drift signal detected on `agent`.
    pub fn note_drift(&self, workspace: &str, agent: &str, signal: &DriftSignal) {
        if let Err(error) = self.store.note_drift(workspace, agent, &signal.summary()) {
            tracing::warn!(%workspace, %agent, %error, "could not persist sub-agent drift signal");
        }
    }
}
