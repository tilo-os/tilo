//! Keeper-private, triggerless personal shortcuts stored per `(person, workspace)`.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use tilo_lock::MutexRecover as _;
use tilo_workspace_service::tilo_automation::{self, Shortcut};

use crate::PersonServices;
use crate::person_doc_store::{read_json_bounded, write_json_bounded};

const FOLDER: &str = "shortcuts";
const MAX_PERSON_SHORTCUTS: usize = 100;
const MAX_STEPS_PER_SHORTCUT: usize = 32;
const MAX_SHORTCUT_ID_LEN: usize = 64;
const MAX_STORE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_STEP_TIMEOUT_SECS: u64 = 300;
const ERR_TOO_LARGE: &str = "personal shortcuts store exceeds size limit";

static SHORTCUT_WRITING: Mutex<()> = Mutex::new(());

#[must_use]
pub fn is_valid_shortcut_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_SHORTCUT_ID_LEN
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && id
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

#[must_use]
pub fn slugify_shortcut_id(name: &str) -> String {
    let (mut out, mut prev_dash) = (String::new(), false);
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !out.is_empty() && !prev_dash {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= MAX_SHORTCUT_ID_LEN {
            break;
        }
    }
    let trimmed = out.trim_end_matches('-');
    if trimmed.is_empty() {
        "shortcut".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn sanitize_personal_shortcut(mut s: Shortcut) -> Result<Shortcut, String> {
    if !s.triggers.is_empty() {
        return Err(
            "personal shortcuts cannot arm background triggers; add triggers from your own device in the Shortcuts app"
                .to_owned(),
        );
    }
    (s.saved_by, s.saved_proof, s.id, s.name) = (
        None,
        None,
        s.id.trim().to_ascii_lowercase(),
        s.name.trim().to_owned(),
    );
    if !is_valid_shortcut_id(&s.id) {
        return Err(format!(
            "shortcut id `{}` must start with a lowercase letter or digit and use only a-z, 0-9, `-`, or `_` (at most {MAX_SHORTCUT_ID_LEN} characters)",
            s.id
        ));
    }
    if s.name.is_empty() {
        return Err("shortcut name must not be empty".to_owned());
    }
    if s.steps.is_empty() {
        return Err("shortcut must contain at least one step".to_owned());
    }
    let total = count_steps(&s.steps);
    if total > MAX_STEPS_PER_SHORTCUT {
        return Err(format!(
            "shortcut has {total} steps; at most {MAX_STEPS_PER_SHORTCUT} are allowed"
        ));
    }
    if let Some(secs) = s.step_timeout_secs {
        s.step_timeout_secs = Some(secs.clamp(1, MAX_STEP_TIMEOUT_SECS));
    }
    Ok(s)
}

fn count_steps(steps: &[tilo_automation::Step]) -> usize {
    steps
        .iter()
        .map(|s| {
            let nested = match &s.kind {
                tilo_automation::StepKind::If {
                    then, otherwise, ..
                } => count_steps(then).saturating_add(count_steps(otherwise)),
                tilo_automation::StepKind::ForEach { body, .. } => count_steps(body),
                _ => 0,
            };
            let fb = match &s.on_error {
                tilo_automation::StepPolicy::Fallback { steps } => count_steps(steps),
                _ => 0,
            };
            1_usize.saturating_add(nested).saturating_add(fb)
        })
        .sum()
}

fn read_store(path: &Path) -> BTreeMap<String, Shortcut> {
    match read_json_bounded::<BTreeMap<String, Shortcut>>(path, MAX_STORE_BYTES, ERR_TOO_LARGE) {
        Ok(Some(mut map)) => {
            for s in map.values_mut() {
                s.triggers.clear();
                (s.saved_by, s.saved_proof) = (None, None);
            }
            map
        }
        Ok(None) => BTreeMap::new(),
        Err(error) => {
            tracing::warn!(%error, "personal shortcuts store could not be read");
            BTreeMap::new()
        }
    }
}

impl PersonServices {
    fn person_shortcuts_path(&self, person: &[u8; 32], workspace: &str) -> Result<PathBuf, String> {
        let ws = collab_types::WorkspaceId::parse(workspace)
            .ok_or_else(|| "not a workspace id".to_owned())?;
        Ok(self
            .person_settings_root(person)
            .join(FOLDER)
            .join(format!("{ws}.json")))
    }

    #[must_use]
    pub fn person_shortcuts(&self, person: &[u8; 32], workspace: &str) -> Vec<Shortcut> {
        let Ok(path) = self.person_shortcuts_path(person, workspace) else {
            return Vec::new();
        };
        let _g = SHORTCUT_WRITING.lock_recover();
        read_store(&path).into_values().collect()
    }

    pub fn save_person_shortcut(
        &self,
        person: &[u8; 32],
        workspace: &str,
        shortcut: Shortcut,
        replace: bool,
    ) -> Result<Shortcut, String> {
        let (shortcut, path) = (
            sanitize_personal_shortcut(shortcut)?,
            self.person_shortcuts_path(person, workspace)?,
        );
        let _g = SHORTCUT_WRITING.lock_recover();
        let mut kept = read_store(&path);
        let exists = kept.contains_key(&shortcut.id);
        if !replace && exists {
            return Err(format!(
                "a personal shortcut with id `{}` already exists; pass `overwrite: true` or use `shortcuts/shortcuts.library#update`",
                shortcut.id
            ));
        }
        if !exists && kept.len() >= MAX_PERSON_SHORTCUTS {
            return Err(format!(
                "at most {MAX_PERSON_SHORTCUTS} personal shortcuts can be kept per workspace"
            ));
        }
        kept.insert(shortcut.id.clone(), shortcut.clone());
        write_json_bounded(&path, &kept, MAX_STORE_BYTES, ERR_TOO_LARGE)?;
        Ok(shortcut)
    }

    pub fn delete_person_shortcut(
        &self,
        person: &[u8; 32],
        workspace: &str,
        id: &str,
    ) -> Result<bool, String> {
        let path = self.person_shortcuts_path(person, workspace)?;
        let _g = SHORTCUT_WRITING.lock_recover();
        let mut kept = read_store(&path);
        if kept.remove(id.trim()).is_none() {
            return Ok(false);
        }
        write_json_bounded(&path, &kept, MAX_STORE_BYTES, ERR_TOO_LARGE)?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_actions::ActionKey;
    use tilo_automation::{Selector, Step, StepKind, TriggerSpec};

    #[test]
    fn sanitize_and_slugify_enforce_invariants() {
        let mut s = Shortcut {
            id: "morning-brief".into(),
            name: "Morning Brief".into(),
            inputs: Vec::new(),
            steps: vec![Step::new(
                "s1",
                StepKind::Invoke {
                    action: ActionKey::new("tilo.events", "events", "list"),
                    resource: Selector::Fixed("events".into()),
                    args: BTreeMap::new(),
                    appearance: None,
                },
            )],
            step_timeout_secs: None,
            output: None,
            grant: Vec::new(),
            triggers: Vec::new(),
            paused: false,
            saved_by: Some("ada".into()),
            saved_proof: None,
        };
        let cleaned = sanitize_personal_shortcut(s.clone()).expect("passes");
        assert!(cleaned.saved_by.is_none() && cleaned.saved_proof.is_none());
        s.triggers.push(TriggerSpec::Once { at_ms: 1_000 });
        assert!(
            sanitize_personal_shortcut(s)
                .unwrap_err()
                .contains("triggers")
        );
        assert_eq!(
            slugify_shortcut_id("Quick Reply Draft!"),
            "quick-reply-draft"
        );
        assert!(is_valid_shortcut_id(&slugify_shortcut_id("  123 / Foo  ")));
        assert!(!is_valid_shortcut_id("../escape") && !is_valid_shortcut_id("Upper"));
    }
}
