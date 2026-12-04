//! Filtered MCP tool surface for hosted turns, parallel read classification, and 1-round finish.

use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tilo_actions::remote::ActionProvider;
use tilo_agent_turn::{Answer, Tools};
use tilo_lock::MutexRecover as _;
use tilo_mcp::McpServer;
use tilo_model_gateway::host_backend::protocol::{ToolCall, ToolDefinition};

/// Tools hidden on headless/hosted turns where no person's window is open.
pub const NO_WINDOW: &[&str] = &["tilo_view", "tilo_watch"];

/// Default `wait_ms` injected for `team/team#start` with `inline: true`.
const INLINE_WAIT_MS: u64 = 60_000;
/// Default `wait_ms` injected for `terminal#run`.
const TERMINAL_WAIT_MS: u64 = 30_000;

/// Per-round 1-round finish state captured from `tilo_do` `reply_if_ok` / `reply_if_asked`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RoundFinish {
    pub reply_if_ok: Option<String>,
    pub reply_if_asked: Option<String>,
    pub any_error: bool,
    pub any_asked: bool,
    pub saw_finish_hint: bool,
}

impl RoundFinish {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn note_hint(&mut self, reply_if_ok: Option<String>, reply_if_asked: Option<String>) {
        if let Some(ok) = reply_if_ok
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            self.reply_if_ok = Some(ok);
            self.saw_finish_hint = true;
        }
        if let Some(asked) = reply_if_asked
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            self.reply_if_asked = Some(asked);
            self.saw_finish_hint = true;
        }
    }

    pub fn note_outcome(&mut self, answer: &Answer) {
        if is_asked_answer(answer) {
            self.any_asked = true;
        } else if answer.is_error {
            self.any_error = true;
        }
    }

    #[must_use]
    pub fn take_reply(&mut self) -> Option<String> {
        let state = std::mem::take(self);
        if !state.saw_finish_hint || state.any_error {
            return None;
        }
        if state.any_asked {
            state.reply_if_asked
        } else {
            state.reply_if_ok
        }
    }
}

/// Whether `answer` indicates an action paused waiting for the person's confirmation.
#[must_use]
pub fn is_asked_answer(answer: &Answer) -> bool {
    let lower = answer.text.to_ascii_lowercase();
    lower.contains("confirmation_required")
        || lower.contains("waiting for your person")
        || lower.contains("needs your person's")
        || lower.contains("asked your person")
}

/// Wrapper over `McpServer<H>` that hides specified tools, injects smart `wait_ms` defaults,
/// strips/captures `reply_if_ok` / `reply_if_asked`, and classifies parallelizable read calls.
pub struct Offered<H> {
    server: Arc<McpServer<H>>,
    hide: Vec<&'static str>,
    round_finish: Arc<Mutex<RoundFinish>>,
}

impl<H> Clone for Offered<H> {
    fn clone(&self) -> Self {
        Self {
            server: Arc::clone(&self.server),
            hide: self.hide.clone(),
            round_finish: Arc::clone(&self.round_finish),
        }
    }
}

impl<H: ActionProvider + Send + Sync + 'static> Offered<H> {
    #[must_use]
    pub fn for_agent(server: Arc<McpServer<H>>) -> Self {
        Self {
            server,
            hide: Vec::new(),
            round_finish: Arc::default(),
        }
    }

    #[must_use]
    pub fn without(mut self, hide: &[&'static str]) -> Self {
        self.hide.extend_from_slice(hide);
        self
    }

    #[must_use]
    pub fn with_round_finish(mut self, round_finish: Arc<Mutex<RoundFinish>>) -> Self {
        self.round_finish = round_finish;
        self
    }

    #[must_use]
    pub fn server(&self) -> &Arc<McpServer<H>> {
        &self.server
    }

    #[must_use]
    pub fn round_finish_handle(&self) -> Arc<Mutex<RoundFinish>> {
        Arc::clone(&self.round_finish)
    }

    pub fn reset_round_finish(&self) {
        self.round_finish.lock_recover().reset();
    }

    #[must_use]
    pub fn take_round_finish(&self) -> Option<String> {
        self.round_finish.lock_recover().take_reply()
    }
}

/// Prepare `tilo_do` arguments: capture 1-round finish hints (`reply_if_ok`, `reply_if_asked`)
/// and inject sensible `wait_ms` defaults for inline coding and terminal runs.
pub fn prepare_tool_call(
    name: &str,
    mut arguments: Value,
    round_finish: &Mutex<RoundFinish>,
) -> Value {
    if name != "tilo_do" {
        return arguments;
    }
    let Some(obj) = arguments.as_object_mut() else {
        return arguments;
    };
    let reply_if_ok = obj
        .remove("reply_if_ok")
        .and_then(|v| v.as_str().map(str::to_owned));
    let reply_if_asked = obj
        .remove("reply_if_asked")
        .and_then(|v| v.as_str().map(str::to_owned));
    if reply_if_ok.is_some() || reply_if_asked.is_some() {
        round_finish
            .lock_recover()
            .note_hint(reply_if_ok, reply_if_asked);
    }
    inject_default_wait_ms(obj);
    arguments
}

fn inject_default_wait_ms(obj: &mut Map<String, Value>) {
    if obj.contains_key("wait_ms") {
        return;
    }
    let path = obj
        .get("path")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .trim();
    if is_inline_team_start(path, obj.get("args")) {
        obj.insert("wait_ms".into(), json!(INLINE_WAIT_MS));
    } else if path == "terminal#run" || path.ends_with("/terminal#run") {
        obj.insert("wait_ms".into(), json!(TERMINAL_WAIT_MS));
    }
}

fn is_inline_team_start(path: &str, args: Option<&Value>) -> bool {
    let is_team_start = path.ends_with("#start") && path.contains("team");
    is_team_start
        && args
            .and_then(|a| a.get("inline"))
            .and_then(Value::as_bool)
            .unwrap_or(false)
}

/// Whether `path` in a `tilo_do` call names a strictly read-only action safe to batch in parallel.
#[must_use]
pub fn is_read_only_action_path(path: &str) -> bool {
    let Some((_, action)) = path.trim().rsplit_once('#') else {
        return false;
    };
    let action = action.trim().to_ascii_lowercase();
    matches!(
        action.as_str(),
        "list"
            | "read"
            | "get"
            | "status"
            | "search"
            | "find"
            | "recall"
            | "graph"
            | "read-between-lines"
            | "open-loops"
            | "summary"
            | "explain"
            | "ambient"
            | "list-in-workspace"
            | "read-text"
            | "list-messages"
            | "read-message"
            | "list-threads"
            | "list-events"
            | "list-calendars"
            | "list-accounts"
            | "list-files"
            | "list-workspaces"
            | "check"
            | "find-servers"
            | "sign-ins"
            | "list-skills"
            | "read-skill"
            | "list-shortcuts"
            | "list-proposals"
    ) || action.starts_with("list-")
        || action.starts_with("list_")
        || action.starts_with("get-")
        || action.starts_with("get_")
        || action.starts_with("read-")
        || action.starts_with("read_")
        || action.starts_with("search-")
        || action.starts_with("search_")
}

/// Whether `call` is safe to execute concurrently with adjacent read calls in the same round.
#[must_use]
pub fn can_run_in_parallel(call: &ToolCall) -> bool {
    match call.name.as_str() {
        "tilo_ls" | "tilo_read" | "tilo_find" | "tilo_link" | "web_search" | "web_fetch"
        | "learned" => true,
        "tilo_do" => {
            if call.input.get("calls").is_some() {
                return false;
            }
            call.input
                .get("path")
                .and_then(Value::as_str)
                .is_some_and(is_read_only_action_path)
        }
        _ => false,
    }
}

/// Annotate `tilo_do`'s schema with the optional `reply_if_ok` / `reply_if_asked` 1-round finish hints.
fn augment_tool_definition(mut def: ToolDefinition) -> ToolDefinition {
    if def.name == "tilo_do"
        && let Some(props) = def
            .input_schema
            .get_mut("properties")
            .and_then(Value::as_object_mut)
    {
        props.entry("reply_if_ok".to_owned()).or_insert_with(|| {
            json!({
                "type": "string",
                "description": "Optional final reply to send immediately after this round if all tool calls succeed, skipping an extra model round."
            })
        });
        props.entry("reply_if_asked".to_owned()).or_insert_with(|| {
            json!({
                "type": "string",
                "description": "Optional reply to send immediately if an action pauses waiting for the person's confirmation."
            })
        });
    }
    def
}

impl<H: ActionProvider + Send + Sync + 'static> Tools for Offered<H> {
    async fn list(&self) -> Result<Vec<ToolDefinition>, String> {
        let tools = self.server.list().await?;
        Ok(tools
            .into_iter()
            .filter(|t| !self.hide.contains(&t.name.as_str()))
            .map(augment_tool_definition)
            .collect())
    }

    async fn call(&self, name: &str, arguments: Value) -> Answer {
        if self.hide.contains(&name) {
            return Answer::failed(format!("`{name}` is not available on this turn"));
        }
        let prepared = prepare_tool_call(name, arguments, &self.round_finish);
        let answer = self.server.call(name, prepared).await;
        self.round_finish.lock_recover().note_outcome(&answer);
        answer
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool_call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            input,
            extra_content: None,
        }
    }

    #[test]
    fn parallel_classifier_allows_reads_and_blocks_writes_or_batches() {
        for name in [
            "tilo_ls",
            "tilo_read",
            "tilo_find",
            "tilo_link",
            "web_search",
            "web_fetch",
            "learned",
        ] {
            assert!(can_run_in_parallel(&tool_call(name, json!({}))), "{name}");
        }
        assert!(can_run_in_parallel(&tool_call(
            "tilo_do",
            json!({"path": "mail/inbox#list-messages"})
        )));
        assert!(can_run_in_parallel(&tool_call(
            "tilo_do",
            json!({"path": "so.tilo.assistant/assistant.context#open-loops"})
        )));
        for verb in ["recall", "graph", "read-between-lines"] {
            assert!(
                can_run_in_parallel(&tool_call(
                    "tilo_do",
                    json!({"path": format!("so.tilo.assistant/assistant.knowledge#{verb}")})
                )),
                "{verb} should run in parallel"
            );
        }
        assert!(!can_run_in_parallel(&tool_call(
            "tilo_do",
            json!({"path": "so.tilo.assistant/assistant.knowledge#ingest-update"})
        )));
        assert!(!can_run_in_parallel(&tool_call(
            "tilo_do",
            json!({"path": "mail/inbox#send"})
        )));
        assert!(!can_run_in_parallel(&tool_call(
            "tilo_do",
            json!({"calls": [{"path": "mail#list"}]})
        )));
        assert!(!can_run_in_parallel(&tool_call("learn", json!({}))));
    }

    #[test]
    fn prepare_tool_call_injects_wait_ms_and_captures_round_finish() {
        let rf = Mutex::new(RoundFinish::default());
        let inline = prepare_tool_call(
            "tilo_do",
            json!({
                "path": "tilo.team/team#start",
                "args": {"inline": true, "job": "fix bug"},
                "reply_if_ok": "Started inline fix.",
                "reply_if_asked": "Waiting for your approval."
            }),
            &rf,
        );
        assert_eq!(inline.get("wait_ms"), Some(&json!(INLINE_WAIT_MS)));
        assert!(inline.get("reply_if_ok").is_none());
        assert!(inline.get("reply_if_asked").is_none());

        rf.lock_recover().note_outcome(&Answer {
            text: "ok".into(),
            pictures: Vec::new(),
            is_error: false,
        });
        assert_eq!(
            rf.lock_recover().take_reply().as_deref(),
            Some("Started inline fix.")
        );

        let term = prepare_tool_call(
            "tilo_do",
            json!({"path": "terminal#run", "args": {"command": "ls"}}),
            &rf,
        );
        assert_eq!(term.get("wait_ms"), Some(&json!(TERMINAL_WAIT_MS)));

        let explicit = prepare_tool_call(
            "tilo_do",
            json!({"path": "terminal#run", "wait_ms": 5000}),
            &rf,
        );
        assert_eq!(explicit.get("wait_ms"), Some(&json!(5000)));
    }

    #[test]
    fn round_finish_chooses_asked_or_aborts_on_error() {
        let mut rf = RoundFinish::default();
        rf.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
        rf.note_outcome(&Answer::failed("confirmation_required: approve send"));
        assert_eq!(rf.take_reply().as_deref(), Some("Needs your nod."));

        let mut rf_err = RoundFinish::default();
        rf_err.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
        rf_err.note_outcome(&Answer::failed("permission denied"));
        assert_eq!(rf_err.take_reply(), None);
    }
}
