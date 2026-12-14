//! Filtered MCP tool surface for hosted turns, parallel read classification, and 1-round finish.

use std::collections::HashSet;
use std::sync::{Arc, Mutex};

use serde_json::{Map, Value, json};
use tilo_actions::remote::ActionProvider;
use tilo_agent_turn::{Answer, Tools};
use tilo_lock::MutexRecover as _;
use tilo_mcp::McpServer;
use tilo_mcp::agent_tools::ToolProgress;
use tilo_model_gateway::host_backend::protocol::{ToolCall, ToolDefinition};

use super::{inline_coder, team, web_search};

/// Tools hidden on headless/hosted turns where no person's window is open.
pub const NO_WINDOW: &[&str] = &["tilo_view", "tilo_watch"];

/// Give an inline sub-agent the full wait allowed by the tool.
const INLINE_WAIT_MS: u64 = tilo_mcp::MAX_WAIT_MS;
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
        self.any_error |= answer.is_error;
    }

    /// Only the action host can say that a question was actually delivered.
    /// Pending calls and partial batches leave the model to follow up.
    fn note_progress(&mut self, progress: ToolProgress) {
        match progress {
            ToolProgress::Complete => {}
            ToolProgress::Asked => self.any_asked = true,
            ToolProgress::Incomplete => self.any_error = true,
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
    let Some((at, team::START)) = path.rsplit_once('#') else {
        return false;
    };
    let Some((provider, team::TEAM)) = at.rsplit_once('/') else {
        return false;
    };
    (provider == team::PROVIDER || Some(provider) == team::PROVIDER.strip_prefix("tilo."))
        && args
            .and_then(Value::as_object)
            .is_some_and(inline_coder::is_inline_args)
}

/// Adjacent reads can overlap. `tilo_do` only resolves its target during execution, so the
/// scheduler has no trusted action contract for it. Even `check` can complete a task.
/// Keep those calls, their batches and their finish hints in the model's order.
#[must_use]
pub(super) fn can_run_in_parallel(reads: &HashSet<String>, call: &ToolCall) -> bool {
    match call.name.as_str() {
        "tilo_do" => false,
        // The turn itself offers these, separately from the workspace's MCP tools.
        web_search::SEARCH_WEB | web_search::READ_PAGE | "learned" => true,
        name => reads.contains(name),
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
            self.round_finish
                .lock_recover()
                .note_progress(ToolProgress::Incomplete);
            return Answer::failed(format!("`{name}` is not available on this turn"));
        }
        let prepared = prepare_tool_call(name, arguments, &self.round_finish);
        let (answer, progress) = self.server.call_with_progress(name, prepared).await;
        self.round_finish.lock_recover().note_progress(progress);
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

    #[tokio::test]
    async fn unresolved_actions_stay_in_order_between_workspace_reads() {
        let server = McpServer::for_agent(
            tilo_actions::remote::TestProvider::new(),
            "workspace".into(),
            "agent",
            "person",
        );
        let reads = crate::agents::steps::reads(&server).await;
        let parallel = |name: &str, input| can_run_in_parallel(&reads, &tool_call(name, input));
        assert!(parallel("tilo_read", json!({"path":"tasks/1"})));
        assert!(parallel("tilo_find", json!({"query":"delivery"})));
        assert!(parallel("search_web", json!({"query":"bus timetable"})));
        assert!(parallel("read_page", json!({"url":"https://example.com"})));
        assert!(parallel("learned", json!({})));
        for input in [
            json!({"path":"tasks/1#check","args":{"done":true}}),
            json!({"path":"mail#read_more"}),
            json!({"path":"unknown#get_or_create"}),
            json!({"path":"mail#list","reply_if_ok":"Done."}),
            json!({"path":"mail#list","reply_if_asked":"Waiting."}),
            json!({"calls":[{"path":"tasks/1#check"},{"path":"tasks/1#read"}]}),
        ] {
            assert!(!parallel("tilo_do", input));
        }
        assert!(!parallel("tilo_status", json!({"undo":true})));
        assert!(!parallel("learn", json!({})));
    }

    #[test]
    fn prepare_tool_call_injects_wait_ms_and_captures_round_finish() {
        let rf = Mutex::new(RoundFinish::default());
        let inline = prepare_tool_call(
            "tilo_do",
            json!({
                "path": "sub-agents/team#start-sub-agent",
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
    fn only_an_inline_start_gets_the_longer_wait() {
        let rf = Mutex::new(RoundFinish::default());
        let prepare = |input| prepare_tool_call("tilo_do", input, &rf);
        let path = "tilo.sub-agents/team#start-sub-agent";
        let nested = prepare(json!({"path":path, "args":{"coding":{"harness":"native"}}}));
        assert_eq!(nested.get("wait_ms"), Some(&json!(INLINE_WAIT_MS)));
        for input in [
            json!({"path":path, "args":{"inline":false}}),
            json!({"path":"unrelated/team#start-sub-agent", "args":{"inline":true}}),
            json!({"path":"other/team#start", "args":{"inline":true}}),
            json!({"path":path, "args":{"inline":true}, "wait_ms":100}),
        ] {
            assert_eq!(prepare(input.clone()), input);
        }
    }

    #[test]
    fn round_finish_chooses_asked_or_aborts_on_error() {
        let mut rf = RoundFinish::default();
        rf.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
        rf.note_progress(ToolProgress::Asked);
        assert_eq!(rf.take_reply().as_deref(), Some("Needs your nod."));

        for words in [
            "permission denied",
            "confirmation_required: approve send",
            "asked your person",
        ] {
            rf.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
            rf.note_outcome(&Answer::failed(words));
            assert_eq!(rf.take_reply(), None);
        }
        // A provider can return arbitrary content. Neither that content nor
        // the turn's second observation of it changes the host receipt.
        rf.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
        rf.note_progress(ToolProgress::Complete);
        rf.note_outcome(&Answer {
            text: "asked your person".into(),
            pictures: Vec::new(),
            is_error: false,
        });
        assert_eq!(rf.take_reply().as_deref(), Some("Done."));
        for other in [ToolProgress::Asked, ToolProgress::Complete] {
            rf.note_hint(Some("Done.".into()), Some("Needs your nod.".into()));
            rf.note_progress(ToolProgress::Incomplete);
            rf.note_progress(other);
            assert_eq!(rf.take_reply(), None);
        }
    }

    #[tokio::test]
    async fn a_failed_or_hidden_tool_cannot_complete_a_hinted_round() {
        let server = McpServer::for_agent(
            tilo_actions::remote::TestProvider::new(),
            "workspace".into(),
            "agent",
            "person",
        );
        let offered = Offered::for_agent(Arc::new(server)).without(&["tilo_watch"]);
        let reply = offered.call("tilo_do", json!({
            "path":"unknown#write", "reply_if_ok":"Saved.", "reply_if_asked":"Approval requested."
        })).await;
        assert!(reply.is_error);
        assert!(offered.take_round_finish().is_none());
        offered
            .round_finish_handle()
            .lock_recover()
            .note_hint(Some("Done.".into()), None);
        let hidden = offered.call("tilo_watch", json!({})).await;
        assert!(hidden.is_error);
        assert!(offered.take_round_finish().is_none());
    }
}
