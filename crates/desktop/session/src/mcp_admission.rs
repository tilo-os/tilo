//! The words a person reads when a program of this login asks to work in one of their
//! workspaces as their agent: what it may do where they already admitted it, and what each preset
//! it may join as allows. One plain line each, so the choice is made from what it means, never
//! from a name alone.

use tilo_action_policy::Answer;
use tilo_action_policy::agent_answers::Preset;
use tilo_sheets::word;

/// What the preset `preset` allows, in one line.
pub(crate) fn preset_line(preset: Preset) -> String {
    word(match preset {
        Preset::Observer => "mcp-server-preset-observer",
        Preset::Contributor => "mcp-server-preset-contributor",
        Preset::Operator => "mcp-server-preset-operator",
    })
}

/// What an agent the workspace already knows may do now, in one line: the preset its answers are,
/// or that its person set them one by one.
pub(crate) fn answers_line(answers: [Answer; 3]) -> String {
    Preset::matching(answers).map_or_else(|| word("mcp-server-admission-custom"), preset_line)
}
