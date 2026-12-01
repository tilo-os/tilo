//! Workspace-shared skills kept alongside supervision state so every member's turns share them.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tilo_lock::MutexRecover as _;
use tilo_person_services::person_skills::{self, NotChanged, SkillView, Skills};

const FILE: &str = "workspace-skills.json";

/// Persisted workspace-level shared skill library.
pub struct WorkspaceSkills {
    root: PathBuf,
    writing: Mutex<()>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct DiskSkills {
    skills: BTreeMap<String, tilo_person_services::person_skills::Skill>,
}

impl WorkspaceSkills {
    #[must_use]
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            writing: Mutex::default(),
        }
    }

    fn path_for(&self, workspace: &str) -> PathBuf {
        self.root.join(workspace).join(FILE)
    }

    fn read_book(path: &Path) -> Skills {
        let Ok(bytes) = std::fs::read(path) else {
            return Skills::default();
        };
        serde_json::from_slice::<DiskSkills>(&bytes).map_or_else(
            |error| {
                tracing::warn!(%error, "workspace skills unreadable; starting empty");
                Skills::default()
            },
            |d| Skills { skills: d.skills },
        )
    }

    #[must_use]
    pub fn list(&self, workspace: &str) -> Skills {
        let _guard = self.writing.lock_recover();
        Self::read_book(&self.path_for(workspace))
    }

    #[must_use]
    pub fn views(&self, workspace: &str) -> Vec<SkillView> {
        self.list(workspace).views()
    }

    #[must_use]
    pub fn names(&self, workspace: &str) -> Vec<String> {
        self.views(workspace).into_iter().map(|v| v.name).collect()
    }

    pub fn apply(
        &self,
        workspace: &str,
        by: Option<&str>,
        (action, given): (&str, &Map<String, Value>),
    ) -> Result<Option<String>, NotChanged> {
        let _guard = self.writing.lock_recover();
        let path = self.path_for(workspace);
        let mut book = Self::read_book(&path);
        let now_ms = tilo_clock::unix_now_ms_i64();
        let outcome =
            person_skills::apply_skill_verb(&mut book, (action, given), (by, now_ms), |_| Ok(()))?;
        let bytes = serde_json::to_vec_pretty(&DiskSkills {
            skills: book.skills,
        })
        .map_err(|e| NotChanged::Refused(e.to_string()))?;
        tilo_files::native::atomic::write_private(&path, &bytes)
            .map_err(|e| NotChanged::Refused(e.to_string()))?;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn workspace_skills_persist_and_list_names() {
        let dir = tempfile::tempdir().unwrap();
        let ws = WorkspaceSkills::new(dir.path().to_path_buf());
        let args = json!({
            "name": "PR Review",
            "work": "Review pull requests",
            "how": "Check tests and error handling first"
        })
        .as_object()
        .cloned()
        .unwrap();
        let id = ws
            .apply("ws-1", Some("assistant"), (person_skills::WRITE, &args))
            .unwrap()
            .unwrap();
        assert!(!id.is_empty());
        assert_eq!(ws.names("ws-1"), vec!["PR Review"]);
    }
}
