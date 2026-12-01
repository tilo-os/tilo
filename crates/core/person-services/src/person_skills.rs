//! Per-person skills stored privately per `(person, workspace)` alongside handed sub-agent records.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use tilo_lock::MutexRecover as _;

use crate::PersonServices;
use crate::person_doc_store::{read_json_bounded, short_id, write_json_bounded};

pub const KIND: &str = "chat.skills";
pub const READ: &str = "read";
pub const WRITE: &str = "write-skill";
pub const CORRECT: &str = "correct-skill";
pub const KEEP_EXAMPLE: &str = "keep-example";
pub const DROP_EXAMPLE: &str = "drop-example";
pub const FORGET: &str = "forget-skill";

const FOLDER: &str = "skills";
const HANDED_FILE: &str = "handed.json";
const MOST_SKILLS: usize = 64;
const MOST_EXAMPLES: usize = 24;
const MOST_HANDED: usize = 1024;
const HANDED_OPEN_MS: i64 = 60_000;
const MAX_STORE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_HANDED_BYTES: u64 = 1024 * 1024;
const ERR_SKILLS_TOO_LARGE: &str = "skills store exceeds size limit";

static SKILLS_WRITING: Mutex<()> = Mutex::new(());
static HANDED_WRITING: Mutex<()> = Mutex::new(());

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillExample {
    pub id: String,
    pub accepted: bool,
    pub text: String,
    #[serde(default)]
    pub note: String,
    pub at: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skill {
    pub name: String,
    pub work: String,
    pub how: String,
    #[serde(default)]
    pub form: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default)]
    pub examples: Vec<SkillExample>,
    pub at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Skills {
    #[serde(default)]
    pub skills: BTreeMap<String, Skill>,
}

impl Skills {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.skills.is_empty()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.skills.len()
    }

    pub fn iter(&self) -> impl Iterator<Item = (&String, &Skill)> {
        self.skills.iter()
    }

    #[must_use]
    pub fn get(&self, id: &str) -> Option<&Skill> {
        self.skills.get(id)
    }

    #[must_use]
    pub fn named(&self, query: &str) -> Option<(String, &Skill)> {
        let q = query.trim();
        if q.is_empty() {
            return None;
        }
        if let Some(skill) = self.skills.get(q) {
            return Some((q.to_owned(), skill));
        }
        self.skills
            .iter()
            .find(|(_, s)| s.name.eq_ignore_ascii_case(q))
            .map(|(id, s)| (id.clone(), s))
    }

    #[must_use]
    pub fn views(&self) -> Vec<SkillView> {
        let mut views: Vec<SkillView> = self
            .skills
            .iter()
            .map(|(id, skill)| SkillView::of(id, skill))
            .collect();
        views.sort_by(|a, b| a.at_ms.cmp(&b.at_ms).then_with(|| a.id.cmp(&b.id)));
        views
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillView {
    pub id: String,
    pub name: String,
    pub work: String,
    pub how: String,
    pub form: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    pub examples: Vec<ExampleView>,
    pub at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExampleView {
    pub id: String,
    pub accepted: bool,
    pub text: String,
    pub note: String,
    pub at_ms: i64,
}

impl SkillView {
    #[must_use]
    pub fn of(id: &str, skill: &Skill) -> Self {
        Self {
            id: id.to_owned(),
            name: skill.name.clone(),
            work: skill.work.clone(),
            how: skill.how.clone(),
            form: skill.form.clone(),
            model: skill.model.clone(),
            examples: skill
                .examples
                .iter()
                .map(|e| ExampleView {
                    id: e.id.clone(),
                    accepted: e.accepted,
                    text: e.text.clone(),
                    note: e.note.clone(),
                    at_ms: e.at,
                })
                .collect(),
            at_ms: skill.at,
            by: skill.by.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HandedSkill {
    pub skill: String,
    pub at_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_ms: Option<i64>,
}

impl HandedSkill {
    #[must_use]
    pub fn is_for(&self, made_ms: i64) -> bool {
        match self.made_ms {
            Some(made) => made == made_ms,
            None => (0..=HANDED_OPEN_MS).contains(&made_ms.saturating_sub(self.at_ms)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotChanged {
    Unknown,
    Unreadable(String),
    Refused(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Write {
    name: String,
    work: String,
    how: String,
    #[serde(default)]
    form: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Correct {
    skill: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    work: Option<String>,
    #[serde(default)]
    how: Option<String>,
    #[serde(default)]
    form: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeepExample {
    skill: String,
    text: String,
    accepted: bool,
    #[serde(default)]
    note: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DropExample {
    skill: String,
    example: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Forget {
    skill: String,
}

#[must_use]
pub fn is_verb(action: &str) -> bool {
    matches!(
        action,
        WRITE | CORRECT | KEEP_EXAMPLE | DROP_EXAMPLE | FORGET
    )
}

#[allow(
    clippy::too_many_lines,
    reason = "dispatches all five skill mutation verbs"
)]
pub fn apply_skill_verb(
    book: &mut Skills,
    (action, given): (&str, &Map<String, Value>),
    (by, now_ms): (Option<&str>, i64),
    validate_model: impl FnOnce(&str) -> Result<(), NotChanged>,
) -> Result<Option<String>, NotChanged> {
    match action {
        WRITE => {
            let a: Write = read_as(given)?;
            let name = said(&a.name, "a skill has a name")?;
            let work = said(&a.work, "a skill says what kind of work it is for")?;
            let model = clean_model(a.model.as_deref(), validate_model)?;
            if book.named(&name).is_some() {
                return Err(NotChanged::Refused(format!(
                    "a skill named {name:?} is already kept"
                )));
            }
            if book.skills.len() >= MOST_SKILLS {
                return Err(NotChanged::Refused(format!(
                    "at most {MOST_SKILLS} skills can be kept per workspace"
                )));
            }
            let id = short_id("sk_", 12);
            book.skills.insert(
                id.clone(),
                Skill {
                    name,
                    work,
                    how: a.how.trim().to_owned(),
                    form: a.form.map(|f| f.trim().to_owned()).unwrap_or_default(),
                    model,
                    examples: Vec::new(),
                    at: now_ms,
                    by: by.map(str::to_owned),
                },
            );
            Ok(Some(id))
        }
        CORRECT => {
            let a: Correct = read_as(given)?;
            let model_update = match a.model.as_deref() {
                Some(m) => Some(clean_model(Some(m), validate_model)?),
                None => None,
            };
            let id = named_in(book, &a.skill)?;
            if let Some(new_name) = a.name.as_deref() {
                let checked = said(new_name, "a skill has a name")?;
                if book.named(&checked).is_some_and(|(other, _)| other != id) {
                    return Err(NotChanged::Refused(format!(
                        "a skill named {checked:?} is already kept"
                    )));
                }
            }
            let skill = book
                .skills
                .get_mut(&id)
                .ok_or_else(|| NotChanged::Refused("skill not found".to_owned()))?;
            if let Some(name) = a.name {
                skill.name = said(&name, "a skill has a name")?;
            }
            if let Some(work) = a.work {
                skill.work = said(&work, "a skill says what kind of work it is for")?;
            }
            if let Some(how) = a.how {
                how.trim().clone_into(&mut skill.how);
            }
            if let Some(form) = a.form {
                form.trim().clone_into(&mut skill.form);
            }
            if let Some(model) = model_update {
                skill.model = model;
            }
            skill.at = now_ms;
            if let Some(writer) = by {
                skill.by = Some(writer.to_owned());
            }
            Ok(Some(id))
        }
        KEEP_EXAMPLE => {
            let a: KeepExample = read_as(given)?;
            let id = named_in(book, &a.skill)?;
            let text = said(&a.text, "an example has text")?;
            let skill = book
                .skills
                .get_mut(&id)
                .ok_or_else(|| NotChanged::Refused("skill not found".to_owned()))?;
            if skill.examples.len() >= MOST_EXAMPLES {
                skill.examples.remove(0);
            }
            skill.examples.push(SkillExample {
                id: short_id("ex_", 10),
                accepted: a.accepted,
                text,
                note: a.note.map(|n| n.trim().to_owned()).unwrap_or_default(),
                at: now_ms,
            });
            skill.at = now_ms;
            Ok(Some(id))
        }
        DROP_EXAMPLE => {
            let a: DropExample = read_as(given)?;
            let id = named_in(book, &a.skill)?;
            let skill = book
                .skills
                .get_mut(&id)
                .ok_or_else(|| NotChanged::Refused("skill not found".to_owned()))?;
            let before = skill.examples.len();
            skill.examples.retain(|e| e.id != a.example.trim());
            if skill.examples.len() == before {
                return Err(NotChanged::Refused(format!(
                    "no example {:?} on that skill",
                    a.example
                )));
            }
            skill.at = now_ms;
            Ok(Some(id))
        }
        FORGET => {
            let a: Forget = read_as(given)?;
            let id = named_in(book, &a.skill)?;
            book.skills.remove(&id);
            Ok(None)
        }
        _ => Err(NotChanged::Unknown),
    }
}

impl PersonServices {
    fn skills_at(&self, person: &[u8; 32], workspace: &str) -> Result<PathBuf, String> {
        let ws = collab_types::WorkspaceId::parse(workspace)
            .ok_or_else(|| "not a workspace id".to_owned())?;
        Ok(self
            .person_settings_root(person)
            .join(FOLDER)
            .join(format!("{ws}.json")))
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn skills_of(&self, person: &[u8; 32], workspace: &str) -> Option<Skills> {
        let path = self.skills_at(person, workspace).ok()?;
        let _guard = SKILLS_WRITING.lock_recover();
        let kept = read_skills(&path);
        (!kept.is_empty()).then_some(kept)
    }

    #[allow(
        clippy::unused_async,
        reason = "async API symmetry across PersonServices"
    )]
    pub async fn skills_action(
        &self,
        person: &[u8; 32],
        workspace: &str,
        by: Option<&str>,
        (action, given): (&str, &Map<String, Value>),
    ) -> Result<Option<String>, NotChanged> {
        if !is_verb(action) {
            return Err(NotChanged::Unknown);
        }
        let path = self
            .skills_at(person, workspace)
            .map_err(NotChanged::Refused)?;
        let _guard = SKILLS_WRITING.lock_recover();
        let mut book = read_skills(&path);
        let now_ms = tilo_clock::unix_now_ms_i64();
        let outcome = apply_skill_verb(&mut book, (action, given), (by, now_ms), |m| {
            self.names_linked_model(person, m)
        })?;
        write_json_bounded(&path, &book, MAX_STORE_BYTES, ERR_SKILLS_TOO_LARGE)
            .map_err(NotChanged::Refused)?;
        Ok(outcome)
    }

    fn handed_at(&self, person: &[u8; 32], workspace: &str) -> Result<PathBuf, String> {
        let ws = collab_types::WorkspaceId::parse(workspace)
            .ok_or_else(|| "not a workspace id".to_owned())?;
        Ok(self
            .person_settings_root(person)
            .join(FOLDER)
            .join(format!("{ws}.{HANDED_FILE}")))
    }

    #[must_use]
    pub fn skill_handed(
        &self,
        person: &[u8; 32],
        workspace: &str,
        sub_agent: &str,
    ) -> Option<HandedSkill> {
        let _guard = HANDED_WRITING.lock_recover();
        handed_kept(&self.handed_at(person, workspace).ok()?).remove(sub_agent)
    }

    pub fn hand_skill(
        &self,
        person: &[u8; 32],
        workspace: &str,
        sub_agent: &str,
        handed: Option<HandedSkill>,
    ) -> Result<(), String> {
        let path = self.handed_at(person, workspace)?;
        let guard = HANDED_WRITING.lock_recover();
        let mut kept = handed_kept(&path);
        match handed {
            Some(h) => {
                kept.insert(sub_agent.to_owned(), h);
            }
            None => {
                if kept.remove(sub_agent).is_none() {
                    return Ok(());
                }
            }
        }
        while kept.len() > MOST_HANDED {
            let Some(oldest) = kept
                .iter()
                .min_by_key(|(_, h)| h.at_ms)
                .map(|(id, _)| id.clone())
            else {
                break;
            };
            kept.remove(&oldest);
        }
        let bytes = serde_json::to_vec(&kept).map_err(|e| e.to_string())?;
        tilo_files::native::atomic::write_private(&path, &bytes).map_err(|e| e.to_string())?;
        drop(guard);
        Ok(())
    }

    fn names_linked_model(&self, person: &[u8; 32], model: &str) -> Result<(), NotChanged> {
        let model = model.trim();
        if model.is_empty() {
            Ok(())
        } else {
            self.person_links_model(person, model)
                .map_err(NotChanged::Refused)
        }
    }
}

fn read_skills(path: &Path) -> Skills {
    match read_json_bounded::<Skills>(path, MAX_STORE_BYTES, ERR_SKILLS_TOO_LARGE) {
        Ok(Some(book)) => book,
        Ok(None) => Skills::default(),
        Err(error) => {
            tracing::warn!(%error, "person skills store could not be read");
            Skills::default()
        }
    }
}

fn handed_kept(path: &Path) -> BTreeMap<String, HandedSkill> {
    match read_json_bounded::<BTreeMap<String, HandedSkill>>(
        path,
        MAX_HANDED_BYTES,
        "handed skills store exceeds size limit",
    ) {
        Ok(Some(map)) => map,
        Ok(None) => BTreeMap::new(),
        Err(error) => {
            tracing::warn!(%error, "which skill a person's sub-agents were handed does not read");
            BTreeMap::new()
        }
    }
}

fn clean_model(
    raw: Option<&str>,
    validate_model: impl FnOnce(&str) -> Result<(), NotChanged>,
) -> Result<Option<String>, NotChanged> {
    let Some(trimmed) = raw.map(str::trim).filter(|m| !m.is_empty()) else {
        return Ok(None);
    };
    validate_model(trimmed)?;
    Ok(Some(trimmed.to_owned()))
}

fn read_as<T: serde::de::DeserializeOwned>(given: &Map<String, Value>) -> Result<T, NotChanged> {
    serde_json::from_value(Value::Object(given.clone()))
        .map_err(|e| NotChanged::Unreadable(e.to_string()))
}

fn said(words: &str, why: &str) -> Result<String, NotChanged> {
    let t = words.trim();
    if t.is_empty() {
        Err(NotChanged::Refused(why.to_owned()))
    } else {
        Ok(t.to_owned())
    }
}

fn named_in(book: &Skills, named: &str) -> Result<String, NotChanged> {
    book.named(named).map(|(id, _)| id).ok_or_else(|| {
        NotChanged::Refused(format!(
            "no skill is kept under the id or the name {named:?}: read the list for them"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn skill_verbs_round_trip_and_validate() {
        let mut book = Skills::default();
        let write =
            json!({"name": "Release Notes", "work": "Draft release notes", "how": "Short bullets"})
                .as_object()
                .cloned()
                .unwrap();
        let id = apply_skill_verb(&mut book, (WRITE, &write), (Some("assistant"), 100), |_| {
            Ok(())
        })
        .unwrap()
        .unwrap();
        assert_eq!(book.len(), 1);
        let ex = json!({"skill": "release notes", "text": "- Shipped X", "accepted": true, "note": "Crisp"})
            .as_object()
            .cloned()
            .unwrap();
        apply_skill_verb(&mut book, (KEEP_EXAMPLE, &ex), (None, 200), |_| Ok(())).unwrap();
        let view = SkillView::of(&id, book.get(&id).unwrap());
        assert_eq!(view.examples.len(), 1);
        let drop_ex = json!({"skill": id, "example": view.examples[0].id})
            .as_object()
            .cloned()
            .unwrap();
        apply_skill_verb(&mut book, (DROP_EXAMPLE, &drop_ex), (None, 300), |_| Ok(())).unwrap();
        assert!(book.get(&id).unwrap().examples.is_empty());
        let forget = json!({"skill": "Release Notes"})
            .as_object()
            .cloned()
            .unwrap();
        apply_skill_verb(&mut book, (FORGET, &forget), (None, 400), |_| Ok(())).unwrap();
        assert!(book.is_empty());
    }
}
