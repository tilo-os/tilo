//! The words a person reads when a program of this login asks to work in one of their
//! workspaces as their agent: what it may do where they already admitted it, and what each preset
//! it may join as allows. The card wraps each explanation above the short role buttons.

use crate::i18n::{t, words};
use tilo_action_policy::Answer;
use tilo_action_policy::agent_answers::Preset;

/// What the person is asked about an agent program, as the card shows it: where it would work and
/// what it would be called.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub(crate) struct Admission {
    /// The workspace it would work in, by name.
    pub(crate) workspace: String,
    /// The agent it is admitted as, by the name its client gives.
    pub(crate) agent: String,
    /// What the workspace already lets this agent do, in one line, where it keeps answers for it:
    /// the card offers to admit it again, keeping them. `None` for an agent the workspace keeps no
    /// answers for, which is asked what it joins as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) now: Option<String>,
    /// What each preset allows, in one line, in the order [`Preset::ALL`]: the choices an agent new
    /// here is admitted by, and none for one the workspace already knows.
    #[serde(default)]
    pub(crate) presets: Vec<String>,
}

impl Admission {
    /// The card for the agent `agent` in the workspace named `workspace`, which holds the answers
    /// `now` for it, if any.
    pub(crate) fn new(workspace: &str, agent: &str, now: Option<[Answer; 3]>) -> Self {
        Self {
            workspace: workspace.to_owned(),
            agent: agent.to_owned(),
            now: now.map(answers_line),
            presets: match now {
                Some(_) => Vec::new(),
                None => Preset::ALL.into_iter().map(preset_line).collect(),
            },
        }
    }
}

/// The same role name on the choice and in the explanation of its permissions.
pub(crate) fn preset_name(preset: Preset) -> String {
    t(&format!("agent-preset-{}-name", preset.key()))
}

/// What the preset allows, also shown when an agent returns to the workspace.
pub(crate) fn preset_line(preset: Preset) -> String {
    let key = match preset {
        Preset::Observer => "agent-preset-observer",
        Preset::Contributor => "agent-preset-contributor",
        Preset::Operator => "agent-preset-operator",
    };
    words(key, &[("role", &preset_name(preset))])
}

/// What an agent the workspace already knows may do now, in one line: the preset its answers are,
/// or that its person set them one by one.
pub(crate) fn answers_line(answers: [Answer; 3]) -> String {
    Preset::matching(answers).map_or_else(|| t("agent-admission-custom"), preset_line)
}
