//! Coding harness trait, protocols, and registry.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use tilo_person_services::model_answers::Interaction;

pub const MODEL: &str = "model";
pub const TILO: &str = "tilo";
pub const EGRESS: &str = "egress";
pub(super) const DOING_LENGTH: usize = 120;

pub(super) fn short(text: &str) -> String {
    let line = text.lines().next().unwrap_or_default().trim();
    let mut end = line.len().min(DOING_LENGTH);
    while !line.is_char_boundary(end) {
        end = end.saturating_sub(1);
    }
    let cut = line.get(..end).unwrap_or_default();
    if cut.len() < text.trim().len() {
        format!("{cut}…")
    } else {
        cut.to_owned()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModelProtocol {
    #[default]
    None,
    AnthropicMessages,
    OpenAiChat,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkDirMode {
    #[default]
    Auto,
    GitWorktree,
    Direct,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Start {
    pub session: Option<String>,
    pub instruction: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub endpoints: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Says {
    Session(String),
    Words(String),
    Doing(String),
    Finished { ok: bool, words: String },
}

pub trait Reads: Send {
    fn line(&mut self, line: &str) -> Vec<Says>;
}

pub trait Harness: Send + Sync {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn model_protocol(&self) -> ModelProtocol;
    fn work_dir_mode(&self) -> WorkDirMode {
        WorkDirMode::Auto
    }
    fn program(&self, start: &Start) -> Program;
    fn message(&self, text: &str) -> Vec<u8>;
    fn reads(&self) -> Box<dyn Reads>;
    fn kind_of(&self, model: &str) -> Interaction;
}

#[derive(Clone, Default)]
pub struct Harnesses {
    known: BTreeMap<String, Arc<dyn Harness>>,
    default_id: Option<String>,
}

impl Harnesses {
    #[must_use]
    pub fn known() -> Self {
        Self::default()
            .with(Arc::new(super::claude_code::ClaudeCode))
            .with_default(super::claude_code::ID)
    }

    #[must_use]
    pub fn from_env() -> Self {
        Self::known()
    }

    #[must_use]
    pub fn with(mut self, harness: Arc<dyn Harness>) -> Self {
        let id = harness.id().to_owned();
        if self.default_id.is_none() {
            self.default_id = Some(id.clone());
        }
        self.known.insert(id, harness);
        self
    }

    #[must_use]
    pub fn with_default(mut self, id: impl Into<String>) -> Self {
        self.default_id = Some(id.into());
        self
    }

    #[must_use]
    pub fn named(&self, id: &str) -> Option<Arc<dyn Harness>> {
        if id.is_empty() {
            return self
                .default_id
                .as_deref()
                .and_then(|d| self.known.get(d))
                .or_else(|| self.known.values().next())
                .cloned();
        }
        self.known.get(id).cloned()
    }

    #[must_use]
    pub fn ids(&self) -> Vec<&str> {
        self.known.keys().map(String::as_str).collect()
    }

    #[must_use]
    pub fn described(&self) -> Vec<(String, String)> {
        self.known
            .values()
            .map(|h| (h.id().to_owned(), h.name().to_owned()))
            .collect()
    }
}
