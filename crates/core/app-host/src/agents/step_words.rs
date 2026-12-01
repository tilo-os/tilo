//! Human-readable step labels and progress descriptions for live agent turns.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tilo_actions::remote::CatalogueRow;
use tilo_lock::MutexRecover as _;
use tilo_model_gateway::host_backend::protocol::ToolCall;

const MAX_NOTE_CHARS: usize = 96;
const MAX_WHY_CHARS: usize = 120;

/// Cache mapping `(app_or_provider, action)` -> human-readable action label from catalogue rows.
#[derive(Default)]
pub struct ActionLabels {
    labels: Mutex<HashMap<(String, String), String>>,
}

impl ActionLabels {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn absorb(&self, rows: &[CatalogueRow]) {
        let mut map = self.labels.lock_recover();
        for row in rows {
            let Some(action) = &row.action else { continue };
            let label = action.action_label.trim();
            if label.is_empty() {
                continue;
            }
            let act_key = action.address.action.to_ascii_lowercase();
            map.insert(
                (row.provider.to_ascii_lowercase(), act_key.clone()),
                label.to_owned(),
            );
            if let Some(short) = row.provider.rsplit('.').next() {
                map.insert((short.to_ascii_lowercase(), act_key), label.to_owned());
            }
        }
    }

    #[must_use]
    pub fn lookup(&self, app: &str, action: &str) -> Option<String> {
        let map = self.labels.lock_recover();
        let app_l = app.trim().to_ascii_lowercase();
        let act_l = action.trim().to_ascii_lowercase();
        map.get(&(app_l.clone(), act_l.clone()))
            .or_else(|| {
                app_l
                    .rsplit('.')
                    .next()
                    .and_then(|s| map.get(&(s.to_owned(), act_l)))
            })
            .cloned()
    }
}

/// One concise human-readable description of a tool step.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepNote {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

/// Structured live progress update for one step of a turn.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StepUpdate {
    pub step: usize,
    pub total: usize,
    pub note: StepNote,
    pub ok: Option<bool>,
}

/// Humanize an app id or path segment (e.g. `so.tilo.word-processor` -> `Word Processor`).
#[must_use]
pub fn humanize_app(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "workspace".to_owned();
    }
    let last = trimmed.rsplit('.').next().unwrap_or(trimmed);
    let cleaned = last.split(['/', '@', '#']).next().unwrap_or(last);
    humanize_words(cleaned)
}

/// Humanize a resource or action target path into a short phrase.
#[must_use]
pub fn humanize_target(path: &str) -> String {
    let trimmed = path.trim().trim_matches('/');
    if trimmed.is_empty() {
        return "workspace".to_owned();
    }
    let without_action = trimmed.split('#').next().unwrap_or(trimmed);
    let parts: Vec<&str> = without_action
        .split('/')
        .filter(|s| !s.is_empty())
        .collect();
    match parts.as_slice() {
        [] => "workspace".to_owned(),
        [app] => humanize_app(app),
        [app, rest @ ..] => {
            let tail = rest.last().copied().unwrap_or_default();
            let app_name = humanize_app(app);
            if tail.is_empty() || tail.starts_with("tl:") || tail.len() > 40 {
                app_name
            } else {
                format!("{app_name} · {}", clamp_note(tail, 42))
            }
        }
    }
}

fn humanize_words(raw: &str) -> String {
    raw.split(['-', '_', ' '])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => {
                    let mut s = first.to_uppercase().to_string();
                    s.push_str(chars.as_str());
                    s
                }
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Collapse whitespace and clip `text` to at most `max_chars` with an ellipsis.
#[must_use]
pub fn clamp_note(text: &str, max_chars: usize) -> String {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    tilo_actions::text::clip_chars_ellipsis(&normalized, max_chars)
}

/// Extract the optional `reason` / `why` explanation from a tool call's input.
#[must_use]
pub fn step_why(input: &Value) -> Option<String> {
    let candidate = input
        .get("reason")
        .or_else(|| input.pointer("/args/reason"))
        .or_else(|| input.get("why"))
        .or_else(|| input.pointer("/args/why"))
        .and_then(Value::as_str)?;
    let clean = clamp_note(candidate, MAX_WHY_CHARS);
    (!clean.is_empty()).then_some(clean)
}

/// Describe `call` in plain, user-facing words, optionally resolving labels from `labels`.
#[must_use]
pub fn describe_step_with(call: &ToolCall, labels: Option<&ActionLabels>) -> StepNote {
    let str_arg = |k: &str| {
        call.input
            .get(k)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let why = step_why(&call.input);
    let (label, detail) = match call.name.as_str() {
        "tilo_ls" => {
            if let Some(paths) = call.input.get("paths").and_then(Value::as_array) {
                (format!("Browsing {} places", paths.len()), None)
            } else if let Some(p) = str_arg("path") {
                (format!("Looking in {}", humanize_target(p)), None)
            } else {
                ("Checking workspace apps".to_owned(), None)
            }
        }
        "tilo_read" => {
            if let Some(paths) = call.input.get("paths").and_then(Value::as_array) {
                (format!("Reading {} items", paths.len()), None)
            } else if let Some(p) = str_arg("path") {
                (format!("Reading {}", humanize_target(p)), None)
            } else {
                ("Reading resource".to_owned(), None)
            }
        }
        "tilo_find" => {
            let q = str_arg("query").map(|q| clamp_note(q, 48));
            ("Searching workspace".to_owned(), q)
        }
        "tilo_link" => (
            "Linking resource".to_owned(),
            str_arg("path").map(humanize_target),
        ),
        "tilo_view" => ("Inspecting open window".to_owned(), None),
        "tilo_do" => describe_do(&call.input, labels),
        "web_search" => (
            "Searching the web".to_owned(),
            str_arg("query").map(|q| clamp_note(q, 56)),
        ),
        "web_fetch" => (
            "Reading web page".to_owned(),
            str_arg("url").map(|u| clamp_note(u, 56)),
        ),
        "answer_with_view" => (
            "Building live view".to_owned(),
            str_arg("title").map(|t| clamp_note(t, 48)),
        ),
        "answer_with_document" => (
            "Sharing live document".to_owned(),
            str_arg("title")
                .or_else(|| str_arg("path"))
                .map(|t| clamp_note(t, 48)),
        ),
        "learn" => ("Saving what I learned".to_owned(), None),
        "correct" => ("Updating saved note".to_owned(), None),
        "forget" => ("Forgetting saved note".to_owned(), None),
        "learned" => ("Checking saved facts".to_owned(), None),
        other => (humanize_words(other), None),
    };
    StepNote {
        label: clamp_note(&label, MAX_NOTE_CHARS),
        detail: detail.map(|d| clamp_note(&d, MAX_NOTE_CHARS)),
        why,
    }
}

fn describe_do(input: &Value, labels: Option<&ActionLabels>) -> (String, Option<String>) {
    if let Some(calls) = input.get("calls").and_then(Value::as_array) {
        let first = calls
            .first()
            .and_then(|c| c.get("path"))
            .and_then(Value::as_str)
            .map(humanize_target);
        return (format!("Running {} actions", calls.len()), first);
    }
    let Some(path) = input.get("path").and_then(Value::as_str).map(str::trim) else {
        return ("Running action".to_owned(), None);
    };
    if path == "terminal#run" || path.ends_with("/terminal#run") {
        let cmd = input
            .pointer("/args/command")
            .and_then(Value::as_str)
            .map(|c| clamp_note(c, 56));
        return ("Running terminal command".to_owned(), cmd);
    }
    if let Some((target, action)) = path.rsplit_once('#') {
        let app = target.split('/').next().unwrap_or(target);
        if let Some(found) = labels.and_then(|l| l.lookup(app, action)) {
            return (found, Some(humanize_target(target)));
        }
        return (
            format!("{} ({})", humanize_words(action), humanize_app(app)),
            None,
        );
    }
    (format!("Working in {}", humanize_target(path)), None)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "1".into(),
            name: name.into(),
            input,
            extra_content: None,
        }
    }

    #[test]
    fn humanizes_tools_targets_and_clamps_long_notes() {
        assert_eq!(humanize_app("so.tilo.word-processor"), "Word Processor");
        assert_eq!(humanize_target("so.tilo.notes/Roadmap"), "Notes · Roadmap");
        let n1 = describe_step_with(
            &call(
                "tilo_do",
                json!({"path": "terminal#run", "args": {"command": "cargo test"}}),
            ),
            None,
        );
        assert_eq!(n1.label, "Running terminal command");
        assert_eq!(n1.detail.as_deref(), Some("cargo test"));

        let n2 = describe_step_with(
            &call(
                "tilo_do",
                json!({"path": "mail/inbox#send-reply", "args": {"reason": "Answering Alice"}}),
            ),
            None,
        );
        assert_eq!(n2.label, "Send Reply (Mail)");
        assert_eq!(n2.why.as_deref(), Some("Answering Alice"));

        let n3 = describe_step_with(&call("tilo_ls", json!({"paths": ["notes", "tasks"]})), None);
        assert_eq!(n3.label, "Browsing 2 places");

        let long = clamp_note(&"word ".repeat(40), 20);
        assert!(long.chars().count() <= 20);
        assert!(long.ends_with('…'));
    }
}
