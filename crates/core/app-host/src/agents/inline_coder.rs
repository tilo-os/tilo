//! Fast in-process native inline coding sub-agent (`inline: true` or `coding.harness = "inline"`).

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::{Map, Value, json};
use tilo_actions::remote::{ActionCallError, Caller};
use tilo_actions::{ActionFailure, ActionOutput, InvocationId, InvocationUpdate};
use tilo_agent_session::model::{CallCause, PlanTurns, with_call_cause};
use tilo_lock::MutexRecover as _;
use tilo_mcp::McpServer;
use tilo_model_gateway::host_backend::protocol::{
    ModelRequest, ModelResponse, StreamEvent, ToolCall,
};
use tilo_resource::Id;
use tilo_server_protocol::WorkspaceId;
use tilo_workspace_agent::{Agent, AgentState, Stands, Sub, WorkspaceAgents, sub};

use super::shortcuts::{RecordedStep, TurnTrace};
use super::supervision::drift::DriftWatch;
use super::{
    Line, Outcome, ServerAgents, Turn, WorkspaceActionProvider, asking, money, offered, skills,
    steps, sub_agents, today,
};

const MAX_INLINE_ROUNDS: usize = 12;
const INLINE_WALL_TIME: Duration = Duration::from_secs(55);
const INLINE_ROUND_TIME: Duration = Duration::from_secs(45);
const INLINE_OUTPUT_TOKENS: u32 = 8_192;
const INLINE_RESULT_BYTES: usize = 48 * 1024;
const MAX_INLINE_ACTIVE: usize = 4;
const MAX_ANSWER_CHARS: usize = 12_000;
const MAX_RECEIPT_ITEMS: usize = 32;
const MAX_PATH_BYTES: usize = 512;
const INLINE_HARNESS_IDS: [&str; 2] = ["inline", "native"];

#[derive(Clone)]
pub struct InlineContext {
    pub agents: ServerAgents,
    pub workspace: String,
    pub workspace_id: WorkspaceId,
    pub parent_turn: Turn,
    pub parent_caller: Caller,
    pub stop: Arc<AtomicBool>,
    pub has_shell: bool,
    pub(super) budget: Option<super::TurnBudget>,
    active_inline: Arc<AtomicUsize>,
}

impl InlineContext {
    #[must_use]
    pub fn new(
        agents: ServerAgents,
        workspace: String,
        workspace_id: WorkspaceId,
        parent_turn: Turn,
        parent_caller: Caller,
        stop: Arc<AtomicBool>,
        has_shell: bool,
    ) -> Self {
        Self {
            agents,
            workspace,
            workspace_id,
            parent_turn,
            parent_caller,
            stop,
            has_shell,
            budget: None,
            active_inline: Arc::new(AtomicUsize::new(0)),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InlineRequest {
    pub name: String,
    pub job: String,
    pub role: String,
    pub instruction: Option<String>,
    pub kind: String,
    pub model: Option<String>,
    pub folder: Option<String>,
    pub skill: Option<String>,
}

fn arg_str<'a>(given: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    given
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn is_inline_harness(harness: &str) -> bool {
    INLINE_HARNESS_IDS
        .iter()
        .any(|a| harness.eq_ignore_ascii_case(a))
}

#[must_use]
pub fn is_inline_args(args: &Map<String, Value>) -> bool {
    args.get("inline").and_then(Value::as_bool) == Some(true)
        || args
            .get("coding")
            .and_then(Value::as_object)
            .and_then(|c| arg_str(c, "harness"))
            .is_some_and(is_inline_harness)
}

fn invalid(reason: impl Into<String>) -> ActionCallError {
    ActionCallError::InvalidRequest {
        reason: reason.into(),
    }
}

fn update_ok(invocation: InvocationId, value: Value) -> InvocationUpdate {
    InvocationUpdate::Succeeded {
        invocation,
        output: ActionOutput {
            value: Some(value),
            resources: Vec::new(),
        },
    }
}

fn update_err(
    invocation: InvocationId,
    code: impl Into<String>,
    message: impl Into<String>,
) -> InvocationUpdate {
    InvocationUpdate::Failed {
        invocation,
        error: ActionFailure {
            code: code.into(),
            message: message.into(),
            details: None,
            retryable: false,
        },
    }
}

pub fn parse_inline_request(
    given: &Map<String, Value>,
) -> Result<Option<InlineRequest>, ActionCallError> {
    let explicit_inline = match given.get("inline") {
        None | Some(Value::Null) => false,
        Some(Value::Bool(flag)) => *flag,
        Some(_) => return Err(invalid("`inline` must be a boolean")),
    };
    let coding_obj = match given.get("coding") {
        None | Some(Value::Null) => None,
        Some(Value::Object(map)) => Some(map),
        Some(_) if explicit_inline => return Err(invalid("`coding` must be an object")),
        Some(_) => return Ok(None),
    };
    let coding_harness = coding_obj.and_then(|c| arg_str(c, "harness"));
    let inline_harness = coding_harness.is_some_and(is_inline_harness);
    if !explicit_inline && !inline_harness {
        return Ok(None);
    }
    if let Some(harness) = coding_harness
        && !inline_harness
    {
        return Err(invalid(format!(
            "`inline: true` runs Tilo's fast native in-process sub-agent and cannot be combined \
             with external harness `{harness}`. Omit `inline` to launch `{harness}` in a machine \
             worktree, or omit `coding.harness` / set `harness: \"inline\"` for inline coding."
        )));
    }
    if let Some(coding) = coding_obj
        && (arg_str(coding, "branch").is_some() || arg_str(coding, "base").is_some())
    {
        return Err(invalid(
            "Inline coding runs directly in the workspace without creating a separate git \
             branch/worktree. Omit `branch`/`base` for inline mode, or omit `inline` to start \
             an external harness with branch isolation.",
        ));
    }

    let name =
        text_field(given, "name", 120, true)?.ok_or_else(|| invalid("`name` is required"))?;
    let job = text_field(given, "job", sub::MAX_JOB, true)?
        .ok_or_else(|| invalid("`job` is required"))?;
    let role = text_field(given, "role", sub::MAX_ROLE, false)?
        .unwrap_or_else(|| "Inline Coder".to_owned());
    let instruction = text_field(given, "instruction", sub::MAX_JOB, false)?;
    let kind =
        text_field(given, "kind", 64, false)?.unwrap_or_else(|| sub::DEFAULT_KIND.to_owned());
    if !sub::KINDS.contains(&kind.as_str()) {
        return Err(invalid(format!(
            "`kind` must be one of: {}",
            sub::KINDS.join(", ")
        )));
    }
    let model = text_field(given, "model", 160, false)?;
    let skill = text_field(given, "skill", 120, false)?;
    let raw_folder = text_field(given, "folder", MAX_PATH_BYTES, false)?.or_else(|| {
        coding_obj
            .and_then(|c| arg_str(c, "repository"))
            .map(str::to_owned)
    });
    let folder = raw_folder.as_deref().map(validate_folder).transpose()?;

    Ok(Some(InlineRequest {
        name,
        job,
        role,
        instruction,
        kind,
        model,
        folder,
        skill,
    }))
}

fn text_field(
    given: &Map<String, Value>,
    field: &str,
    max_bytes: usize,
    required: bool,
) -> Result<Option<String>, ActionCallError> {
    let text = match given.get(field) {
        None | Some(Value::Null) => None,
        Some(Value::String(raw)) => Some(raw.trim()).filter(|s| !s.is_empty()),
        Some(_) => {
            return Err(invalid(if required {
                format!("`{field}` is required")
            } else {
                format!("`{field}` must be text")
            }));
        }
    };
    let Some(text) = text else {
        return if required {
            Err(invalid(format!("`{field}` is required")))
        } else {
            Ok(None)
        };
    };
    if text.len() > max_bytes {
        return Err(invalid(format!(
            "`{field}` exceeds the {max_bytes}-byte limit"
        )));
    }
    Ok(Some(text.to_owned()))
}

fn validate_folder(raw: &str) -> Result<String, ActionCallError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(invalid("`folder` must not be empty"));
    }
    if trimmed.len() > MAX_PATH_BYTES {
        return Err(invalid(format!("`folder` exceeds {MAX_PATH_BYTES} bytes")));
    }
    if trimmed.chars().any(char::is_control) {
        return Err(invalid("`folder` must not contain control characters"));
    }
    if trimmed.split('/').any(|p| p == "..") {
        return Err(invalid("`folder` must not traverse parent folders (`..`)"));
    }
    let kept = trimmed.trim_end_matches('/');
    Ok(if kept.is_empty() { "/" } else { kept }.to_owned())
}

struct ActiveGuard(Arc<AtomicUsize>);

impl ActiveGuard {
    fn acquire(counter: &Arc<AtomicUsize>) -> Option<Self> {
        let mut current = counter.load(Ordering::SeqCst);
        loop {
            if current >= MAX_INLINE_ACTIVE {
                return None;
            }
            match counter.compare_exchange(
                current,
                current.saturating_add(1),
                Ordering::SeqCst,
                Ordering::SeqCst,
            ) {
                Ok(_) => return Some(Self(Arc::clone(counter))),
                Err(next) => current = next,
            }
        }
    }
}

impl Drop for ActiveGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

struct InlineModel {
    turns: Box<dyn PlanTurns>,
    cause: CallCause,
}

impl tilo_agent_turn::Model for InlineModel {
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
    ) -> Result<ModelResponse, String> {
        self.turn_streaming(request, key, deadline, &mut |_| {})
    }

    fn turn_streaming(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
        heard: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, String> {
        with_call_cause(self.cause.clone(), || {
            self.turns
                .turn_streaming(request, key, deadline, false, heard)
                .map_err(|error| format!("Inline model did not answer: {}", error.message))
        })
    }
}

#[allow(
    clippy::too_many_lines,
    reason = "inline coder turn execution and budget settlement"
)]
pub async fn run(
    ctx: &InlineContext,
    req: InlineRequest,
    invocation: InvocationId,
    roster: &WorkspaceAgents,
    skill_text: Option<&str>,
) -> InvocationUpdate {
    let Some(_guard) = ActiveGuard::acquire(&ctx.active_inline) else {
        return update_err(
            invocation,
            "refused",
            format!("At most {MAX_INLINE_ACTIVE} inline sub-agents may run at once in one turn."),
        );
    };

    let day = today();
    let root_payer = sub_agents::payer(&ctx.parent_turn);
    let live_payer = roster
        .get(&Id::from_raw(root_payer.id.0.as_str()))
        .cloned()
        .unwrap_or_else(|| root_payer.clone());
    let limit = live_payer.spend_limit_micros;
    let spent_before = live_payer.spent_on(&day);
    if let Some(limit) = limit
        && spent_before >= limit
    {
        return update_err(
            invocation,
            "refused",
            format!(
                "Cannot start inline sub-agent: today's spending limit of {} is reached.",
                money(limit)
            ),
        );
    }

    let hash = blake3::hash(
        format!(
            "{}\0{}\0{}",
            ctx.workspace, ctx.parent_turn.cause, invocation.0
        )
        .as_bytes(),
    )
    .to_hex();
    let child_id = format!("inline-{}", hash.get(..12).unwrap_or("worker"));
    let child_turn = build_child_turn(ctx, &req, &child_id, &live_payer);
    let job_label: String = req.job.chars().take(120).collect();
    let child_caller = ctx
        .parent_caller
        .clone()
        .working_under(child_id.clone(), &req.name)
        .in_agent_session(format!("agent-session:{child_id}"))
        .asked(&job_label);

    let trace = TurnTrace::default();
    let mut child_provider =
        WorkspaceActionProvider::new(ctx.agents.actions.clone(), ctx.workspace_id)
            .serving_ask(&job_label)
            .with_trace(trace.clone());
    if let Some(turn_skills) = skills::TurnSkills::for_turn(
        &ctx.agents.workspaces,
        ctx.agents.supervision().cloned(),
        &ctx.workspace,
        ctx.workspace_id,
        &child_turn,
    ) {
        child_provider = child_provider.answering(turn_skills);
    }

    let child_stop = Arc::new(AtomicBool::new(ctx.stop.load(Ordering::Relaxed)));
    let call_cause = CallCause::turn().with_name(format!("inline:{}", req.name));
    let (model_factory, _) = match ctx
        .agents
        .model_for_turn(
            (&ctx.workspace, ctx.workspace_id),
            &child_turn,
            &day,
            ctx.budget.clone(),
            Arc::clone(&child_stop),
            false,
        )
        .await
    {
        Ok(m) => m,
        Err(why) => return update_err(invocation, "inline_model_unavailable", why),
    };
    let build_cause = call_cause.clone();
    let turns =
        match tokio::task::spawn_blocking(move || with_call_cause(build_cause, || model_factory()))
            .await
        {
            Ok(Some(t)) => t,
            Ok(None) => {
                return update_err(
                    invocation,
                    "inline_model_unavailable",
                    "This workspace's server has no model configured for inline sub-agents.",
                );
            }
            Err(error) => {
                return update_err(invocation, "inline_model_unavailable", error.to_string());
            }
        };

    let server = match McpServer::for_turn(child_provider.clone(), child_caller) {
        Ok(s) => offered::Offered::for_agent(Arc::new(s.with_observation(steps::observed())))
            .without(offered::NO_WINDOW),
        Err(e) => return update_err(invocation, "inline_tools_failed", e.to_string()),
    };
    let reads = steps::reads(server.server()).await;

    let system = build_system_prompt(&req, ctx.has_shell, false, skill_text);
    let user_prompt = match req.folder.as_deref() {
        Some(folder) => format!("Target folder: {folder}\n\nJob:\n{}", req.job),
        None => req.job.clone(),
    };
    let asked = tilo_agent_turn::Asked {
        sees: turns.sees(),
        budget: limit.map(|l| l.saturating_sub(spent_before)),
        most_rounds: Some(MAX_INLINE_ROUNDS),
        output_tokens: INLINE_OUTPUT_TOKENS,
        result_bytes: INLINE_RESULT_BYTES,
        allow_silent: false,
        round_time: INLINE_ROUND_TIME,
        key: format!("{child_id}:{}", ctx.parent_turn.cause),
        ..tilo_agent_turn::Asked::new(system, user_prompt)
    };
    let model = Arc::new(Mutex::new(InlineModel {
        turns: asking::again(turns, Arc::clone(&child_stop)),
        cause: call_cause,
    }));
    let doing = InlineDoing::new(Arc::clone(&ctx.stop), Arc::clone(&child_stop), reads);

    let (outcome, cost, timed_out) = match tokio::time::timeout(
        INLINE_WALL_TIME,
        tilo_agent_turn::work(&server, model, &asked, &doing),
    )
    .await
    {
        Ok((outcome, cost)) => (outcome, cost, false),
        Err(elapsed) => {
            tracing::warn!(%elapsed, child = %child_id, "inline coding sub-agent reached wall-time limit");
            child_stop.store(true, Ordering::SeqCst);
            (
                Outcome::Stopped(
                    "Inline coding sub-agent reached its 55-second time limit before finishing."
                        .to_owned(),
                ),
                doing.spent.load(Ordering::Relaxed),
                true,
            )
        }
    };
    if cost > 0 {
        ctx.agents
            .charge(&ctx.workspace, &live_payer, &day, cost)
            .await;
    }

    if matches!(outcome, Outcome::Cancelled) && ctx.stop.load(Ordering::Relaxed) {
        return InvocationUpdate::Cancelled {
            invocation,
            message: Some("Inline coding sub-agent stopped because the turn was cancelled.".into()),
        };
    }
    let (status, answer) = match outcome {
        Outcome::Answered(w) => ("completed", w),
        Outcome::Stopped(w) => (if timed_out { "timed_out" } else { "stopped" }, w),
        Outcome::Cancelled if doing.drift_stopped.load(Ordering::Relaxed) => (
            "stopped",
            "Stopped because repeated tool calls were looping without making progress.".to_owned(),
        ),
        Outcome::Cancelled => (
            "stopped",
            "Inline coding sub-agent stopped before finishing.".to_owned(),
        ),
        Outcome::Failed(why) => return update_err(invocation, "inline_sub_agent_failed", why),
    };

    let (files_changed, commands_run) = collect_receipt(&trace.succeeded_steps());
    let answer: String = answer.trim().chars().take(MAX_ANSWER_CHARS).collect();
    let mut payload = json!({
        "mode": "inline",
        "status": status,
        "agent": child_id,
        "name": req.name,
        "role": req.role,
        "answer": answer,
        "steps": doing.steps.load(Ordering::Relaxed),
        "errors": doing.errors.load(Ordering::Relaxed),
        "cost_micros": cost,
    });
    if let Some(map) = payload.as_object_mut() {
        if let Some(folder) = &req.folder {
            map.insert("folder".into(), json!(folder));
        }
        if !files_changed.is_empty() {
            map.insert("files_changed".into(), json!(files_changed));
        }
        if !commands_run.is_empty() {
            map.insert("commands_run".into(), json!(commands_run));
        }
    }
    update_ok(invocation, payload)
}

fn build_child_turn(
    ctx: &InlineContext,
    req: &InlineRequest,
    child_id: &str,
    live_payer: &Agent,
) -> Turn {
    let parent = &ctx.parent_turn.agent;
    let child_depth = parent.sub.as_ref().map_or(0, |s| s.depth).saturating_add(1);
    let mut ancestors = vec![parent.clone()];
    if let Some(line) = &ctx.parent_turn.line {
        ancestors.extend(line.ancestors.iter().cloned());
    }
    let child_agent = Agent {
        id: tilo_resource::Atom(child_id.to_owned()),
        name: req.name.clone(),
        instruction: req.instruction.clone(),
        state: AgentState::Active,
        acts_for: parent.acts_for.clone(),
        model: req.model.clone(),
        sub: Some(Sub {
            started_by: parent.id.0.clone(),
            depth: child_depth,
            job: req.job.clone(),
            role: req.role.clone(),
            kind: req.kind.clone(),
            stands: Stands::Working,
            ..Sub::default()
        }),
        ..Agent::default()
    };
    Turn {
        agent: child_agent,
        person: ctx.parent_turn.person.clone(),
        ask: ctx.parent_turn.ask.clone(),
        conversation: ctx.parent_turn.conversation.clone(),
        cause: format!("{}:{child_id}", ctx.parent_turn.cause),
        request: req.job.clone(),
        history: Vec::new(),
        asked: req.name.clone(),
        invocation: None,
        typed: true,
        saved_by: ctx.parent_turn.saved_by.clone(),
        direct: false,
        private: false,
        line: Some(Line {
            root: live_payer.clone(),
            starter: Some(parent.clone()),
            ancestors,
            from_starter: true,
        }),
        task: None,
    }
}

pub fn build_system_prompt(
    req: &InlineRequest,
    has_shell: bool,
    web_allowed: bool,
    skill_text: Option<&str>,
) -> String {
    let folder_note = req.folder.as_deref().map_or_else(String::new, |folder| {
        format!(
            " Focus on workspace folder `{folder}` (list/read files under `{folder}` and `cd` there before running repo commands)."
        )
    });
    let shell_note = if has_shell {
        " You can run workspace shell commands, scripts, git checks, and tests directly via \
         `tilo_do` on `terminal#run` (`args: {command}`, pass `wait_ms: 30000` for builds/tests). \
         Your shell is isolated and preserves `cwd` between calls; combine related read/check \
         commands with `&&` to minimize rounds."
    } else {
        " No workspace shell is attached on this server; inspect and edit code through workspace \
         file actions (`files#list`, `files#read-text`, `files#write-file`) and Code Editor."
    };
    let web_note = if web_allowed {
        " Public technical docs are reachable via `tilo.web/web#{search,read}` if needed."
    } else {
        ""
    };
    let section = |label: &str, opt: Option<&str>| {
        opt.map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or_else(String::new, |t| format!("\n\n{label}:\n{t}"))
    };
    format!(
        "You are {name} ({role}), a fast native inline coding sub-agent running in-process for \
         the workspace's assistant. Complete the assigned coding/inspection job quickly, \
         accurately, and in as few rounds as possible (max {MAX_INLINE_ROUNDS} rounds).{folder_note}\n\
         Tools:\n\
         - Search and read workspace files with `tilo_find` (use `read: 3` for instant \
           content), `tilo_do` on `files#list` (`args: {{folder?}}`) and `files#read-text` \
           (`args: {{file}}`), or `tilo_ls` / `tilo_read` for Code Editor and other workspace apps.\n\
         - Edit workspace files with undoable History: `tilo_do` on `files#write-file` \
           (`args: {{folder?, name, text, replace: true}}`) or Code Editor actions.\n\
         -{shell_note}{web_note}\n\
         - Batch independent `tilo_find`, `tilo_ls` and `tilo_read` calls in the same round \
           to run them in parallel. `tilo_do` calls run in order.\n\
         - Never fabricate file contents, diffs, or command output. Verify code edits with a \
           targeted check or test when a shell is available.\n\
         - If an action asks the person for confirmation (`Your person is asked...`), do not retry \
           it; report clearly what needs confirmation.\n\
         - You have no Chat access; your final text answer is returned directly to your starter \
           assistant. End with a concise, factual report: what you found or changed, exact file \
           paths touched, verification results, and any caveats.{extra}{skill}",
        name = req.name,
        role = req.role,
        extra = section("Additional instructions", req.instruction.as_deref()),
        skill = section("Skill", skill_text),
    )
}

#[must_use]
pub fn collect_receipt(steps: &[RecordedStep]) -> (Vec<String>, Vec<String>) {
    let (mut files, mut commands) = (Vec::new(), Vec::new());
    let mut push_file = |path: String| {
        if files.len() < MAX_RECEIPT_ITEMS && !files.contains(&path) {
            files.push(path);
        }
    };
    for step in steps {
        match (step.app_id.as_str(), step.action.as_str()) {
            ("so.tilo.file-explorer" | "so.tilo.files", "write-file") => {
                let path = step
                    .output
                    .as_ref()
                    .and_then(|o| o.get("path"))
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .or_else(|| {
                        let name = step.args.get("name").and_then(Value::as_str)?;
                        let folder = step
                            .args
                            .get("folder")
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .trim()
                            .trim_matches('/');
                        Some(if folder.is_empty() {
                            name.to_owned()
                        } else {
                            format!("{folder}/{name}")
                        })
                    });
                if let Some(path) = path {
                    push_file(path);
                }
            }
            ("so.tilo.code-editor", "new-file" | "replace-text" | "replace-range") => {
                if let Some(file) = step
                    .args
                    .get("file")
                    .or_else(|| step.args.get("name"))
                    .and_then(Value::as_str)
                {
                    push_file(file.to_owned());
                }
            }
            ("so.tilo.terminal", "run") if commands.len() < MAX_RECEIPT_ITEMS => {
                if let Some(cmd) = step
                    .args
                    .get("command")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|c| !c.is_empty())
                {
                    commands.push(cmd.chars().take(160).collect());
                }
            }
            _ => {}
        }
    }
    (files, commands)
}

struct InlineDoing {
    parent_stop: Arc<AtomicBool>,
    child_stop: Arc<AtomicBool>,
    reads: HashSet<String>,
    drift: Mutex<DriftWatch>,
    drift_stopped: AtomicBool,
    steps: AtomicUsize,
    errors: AtomicUsize,
    spent: AtomicU64,
}

impl InlineDoing {
    fn new(
        parent_stop: Arc<AtomicBool>,
        child_stop: Arc<AtomicBool>,
        reads: HashSet<String>,
    ) -> Self {
        Self {
            parent_stop,
            child_stop,
            reads,
            drift: Mutex::new(DriftWatch::new()),
            drift_stopped: AtomicBool::new(false),
            steps: AtomicUsize::new(0),
            errors: AtomicUsize::new(0),
            spent: AtomicU64::new(0),
        }
    }
}

impl tilo_agent_turn::Doing<offered::Offered<WorkspaceActionProvider>> for InlineDoing {
    fn stopped(&self) -> bool {
        if self.parent_stop.load(Ordering::Relaxed) {
            self.child_stop.store(true, Ordering::Relaxed);
            return true;
        }
        self.child_stop.load(Ordering::Relaxed) || self.drift_stopped.load(Ordering::Relaxed)
    }

    fn can_run_in_parallel(&self, call: &ToolCall) -> bool {
        offered::can_run_in_parallel(&self.reads, call)
    }

    fn called(
        &self,
        call: &ToolCall,
        _step: tilo_agent_turn::Step,
        answer: &tilo_agent_turn::Answer,
    ) {
        self.steps.fetch_add(1, Ordering::Relaxed);
        if answer.is_error {
            self.errors.fetch_add(1, Ordering::Relaxed);
        }
        if self.drift.lock_recover().observe(call, answer).is_some() {
            self.drift_stopped.store(true, Ordering::Relaxed);
            self.child_stop.store(true, Ordering::Relaxed);
        }
    }

    fn spent(&self, total: u64) {
        self.spent.store(total, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "test assertions")]
    use super::*;

    fn map(v: Value) -> Map<String, Value> {
        match v {
            Value::Object(m) => m,
            _ => Map::new(),
        }
    }

    #[test]
    fn parse_inline_and_prompt() {
        for non_inline in [
            json!({"name": "Research", "job": "Find docs"}),
            json!({"name": "Refactor", "job": "x", "coding": {"repository": "app", "harness": "claude-code"}}),
        ] {
            let m = map(non_inline);
            assert!(!is_inline_args(&m) && parse_inline_request(&m).unwrap().is_none());
        }

        for (raw, want_folder) in [
            (
                json!({"name": "Fix", "job": "Fix bug", "folder": "my-repo/", "inline": true}),
                Some("my-repo"),
            ),
            (
                json!({"name": "Check", "job": "Check", "coding": {"repository": "svc", "harness": "inline"}}),
                Some("svc"),
            ),
            (
                json!({"name": "Script", "job": "Run", "coding": {"repository": "scripts", "harness": "native"}}),
                Some("scripts"),
            ),
        ] {
            let m = map(raw);
            assert!(is_inline_args(&m));
            let parsed = parse_inline_request(&m).unwrap().unwrap();
            assert_eq!(parsed.folder.as_deref(), want_folder);
            assert_eq!(parsed.role, "Inline Coder");
        }

        for bad in [
            json!({"name": "Bad", "job": "x", "inline": true, "coding": {"repository": "app", "harness": "claude-code"}}),
            json!({"name": "Bad", "job": "x", "inline": true, "coding": {"repository": "app", "branch": "feat/x"}}),
            json!({"name": "Bad", "job": "x", "folder": "../secret", "inline": true}),
        ] {
            assert!(matches!(
                parse_inline_request(&map(bad)),
                Err(ActionCallError::InvalidRequest { .. })
            ));
        }

        let req = InlineRequest {
            name: "Quick Fix".into(),
            job: "Fix bug".into(),
            role: "Inline Coder".into(),
            instruction: Some("Keep changes minimal.".into()),
            kind: "subtask".into(),
            model: None,
            folder: Some("backend".into()),
            skill: None,
        };
        let p = build_system_prompt(&req, true, true, Some("Use strict types."));
        for s in [
            "`backend`",
            "terminal#run",
            "files#write-file",
            "tilo.web/web",
            "Keep changes minimal.",
            "Use strict types.",
            "no Chat access",
        ] {
            assert!(p.contains(s), "missing {s}");
        }
        let no_shell = build_system_prompt(&req, false, false, None);
        assert!(no_shell.contains("No workspace shell") && !no_shell.contains("tilo.web/web"));
    }
}
