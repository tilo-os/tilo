//! One agent turn over the workspace's MCP tools.
//!
//! Every agent in Tilo works through one tool set: what the workspace's MCP server lists
//! (`tilo_ls`, `tilo_read`, `tilo_do`, `tilo_find`, `tilo_view`, `tilo_watch` and the rest). A turn
//! lists those tools as the model's, sends every call the model makes to them, and hands the model
//! what each answered, until the model answers in words, its person stops it, its spending limit
//! is reached or, where it has a limit of rounds, its rounds are spent ([`work`]).
//!
//! What the turn works with is the caller's: where its tools are answered ([`Tools`]: an MCP
//! server in the same process on a server, or the device's session asked over the agent's own
//! link, [`SessionTools`]), the model that answers ([`Model`]), and what the agent's person is told as it
//! works ([`Doing`]). Tools of the caller's own beside the workspace's (a web search, a view the
//! answer is) are offered with [`Asked::own_tools`] and answered by [`Doing::own`]. What its
//! person writes while it works is taken in between its rounds ([`Doing::went_on`]). What the
//! model writes while it answers is handed on as it comes ([`Doing::hear`]), and each tool step
//! is told where it stands among the calls of its answer ([`Step`]). A log line of a call names
//! its tool and its arguments' names and sizes, never a value or an answer ([`logged`]).

use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use agent_provider_config::protocol::{
    Content, Message, ModelRequest, ModelResponse, Role, StopReason, StreamEvent, ToolCall,
    ToolChoice, ToolDefinition, ToolResult,
};
use serde_json::Value;

mod carried;
mod compact;
mod hearing;
pub mod logged;
mod session_tools;
pub use carried::{Carried, carried};
pub use hearing::Hearing;
pub use session_tools::SessionTools;
pub use tilo_session_actions::SessionActions;

/// Validate a view before a turn sends or rewrites it. Each reader resolves app names
/// under their own grants.
///
/// # Errors
/// Returns the first syntax diagnostic for the model to correct on its next call.
#[cfg(feature = "written-views")]
pub fn check_written_view(source: &str) -> Result<(), String> {
    if let Err(diagnostics) = tilolang::written::check_view_ui(source) {
        let Some(first) = diagnostics.first() else {
            return Err("Check the view syntax and try again.".to_owned());
        };
        return Err(format!(
            "Fix the view at line {}, column {} ({}): {}",
            first.line, first.col, first.code, first.message
        ));
    }
    Ok(())
}

/// How long the tools may take to say what they are or to answer one call.
pub const TOOL_TIME: Duration = Duration::from_secs(120);
/// The most bytes of one tool's words the model is handed; past it the answer says to ask for less.
pub const MOST_RESULT_BYTES: usize = 48 * 1024;
/// The most pictures one tool answer shows a model that sees.
const MOST_PICTURES: usize = 4;
/// How many answers in a row that could not be used are asked again before the turn ends.
const MOST_UNUSABLE: usize = 2;
/// Minimum bumped output token cap when retrying after an empty output-limit response.
const MIN_RETRY_OUTPUT_TOKENS: u32 = 2_048;
/// Maximum bumped output token cap when retrying after an empty output-limit response.
const MAX_RETRY_OUTPUT_TOKENS: u32 = 16_384;

/// What an agent that answered without words is asked, once.
const SAY_WHAT_YOU_DID: &str =
    "Answer the person now in a few plain sentences: what you did, and what you could not do.";
/// What an agent that hit its output token limit with no visible words is asked, once.
const OUTPUT_LIMIT_RETRY: &str = "Your previous reply hit the output token limit before producing \
     any visible text. Keep your internal reasoning very brief and write your reply to the person \
     directly.";
/// What its person is told when an agent hits the output token limit without visible words even
/// after retrying.
const OUTPUT_LIMIT_EMPTY: &str = "My model reached its output limit before writing a visible \
     reply. Try again, or pick a lower reasoning effort or different model.";
const REVIEW_TRUNCATED: &str =
    "The review reached its output limit before the finding was complete.";
const REVIEW_EMPTY: &str = "The reviewer returned no finding.";
/// What its person is told when the turn's spending budget is reached.
const SPENDING_LIMIT_REACHED: &str = "I stopped: today's spending limit for me is reached. \
     Raise it in the workspace's settings to let me go on.";
/// What an agent out of rounds is asked, with no tools, so its person hears where it got to.
const OUT_OF_STEPS: &str = "You have no steps left in this turn. Answer the person now in a few \
     plain sentences: what you did, what is still open, and how they can let you go on.";
/// What its person is told when an agent out of rounds said nothing either.
const STOPPED_UNFINISHED: &str =
    "I stopped after many steps without finishing. Tell me how to go on.";
/// What the model is told before what its person wrote while it worked.
pub const CAME_SINCE: &str = "While you were working, your person wrote again. Take it into your \
     work: answer what they wrote last, and keep anything from before that still holds.";
/// What the model reads before the reason its last answer was not used.
const UNUSABLE: &str = "Your last answer could not be used, and none of its calls ran";

/// The model a turn asks, holding its credential: one blocking call per round.
pub trait Model: Send {
    /// Answer `request` by `deadline`. `key` names the round, the same for every attempt at it.
    ///
    /// # Errors
    /// The model did not answer, in words its person reads.
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
    ) -> Result<ModelResponse, String>;

    /// [`Self::turn`], handing what the model writes to `heard` while it writes: its words and
    /// thought as they arrive, and a break where a call is asked again. Presentation only: the
    /// answer returned is what counts. A model with nothing to hand on answers whole.
    ///
    /// # Errors
    /// The model did not answer, in words its person reads.
    fn turn_streaming(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
        heard: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, String> {
        let _ = heard;
        self.turn(request, key, deadline)
    }
}

impl Model for Box<dyn Model> {
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
    ) -> Result<ModelResponse, String> {
        (**self).turn(request, key, deadline)
    }

    fn turn_streaming(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
        heard: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, String> {
        (**self).turn_streaming(request, key, deadline, heard)
    }
}

/// Where a tool step stands among the calls of the model's answer that asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Step {
    /// Which call it is, counted from nought.
    pub nth: usize,
    /// How many calls the answer holds.
    pub of: usize,
}

impl Step {
    /// Whether it is the answer's last call: once it is done, so are the answer's calls.
    #[must_use]
    pub const fn last(self) -> bool {
        self.nth.saturating_add(1) >= self.of
    }
}

/// Where a turn's tools are answered: what they are, and what one call of them answered.
pub trait Tools: Send + Sync {
    /// The tools, as a model is told them.
    ///
    /// # Errors
    /// They did not say what they are in time, or answered something else, in words its person
    /// reads.
    fn list(&self) -> impl Future<Output = Result<Vec<ToolDefinition>, String>> + Send;
    /// Call tool `name` with `arguments`: what it answered, as the model reads it.
    fn call(&self, name: &str, arguments: Value) -> impl Future<Output = Answer> + Send;
}

/// What a turn tells its person as it works, and how they stop it. `T` is where its tools are
/// answered.
pub trait Doing<T>: Send + Sync {
    /// Whether the person stopped the turn: no tool is begun after a stop.
    fn stopped(&self) -> bool;
    /// The turn is about to run `call`, at `step` of its answer's calls.
    fn calling(&self, call: &ToolCall, step: Step) -> impl Future<Output = ()> + Send {
        let _ = (call, step);
        async {}
    }
    /// Carry out `call`, at `step` of its answer's calls, by `work`, which answers it (the
    /// caller's own tool or the workspace's): what it answered. Between [`Self::calling`] and
    /// [`Self::called`], so whoever times or notes a step can wrap the call itself.
    fn carry_out<W>(
        &self,
        call: &ToolCall,
        step: Step,
        work: W,
    ) -> impl Future<Output = Answer> + Send
    where
        W: Future<Output = Answer> + Send,
    {
        let _ = (call, step);
        work
    }
    /// `call`, at `step` of its answer's calls, answered `answer`. After the last step the
    /// answer's calls are done ([`Step::last`]); a stop leaves the rest untold.
    fn called(&self, call: &ToolCall, step: Step, answer: &Answer) {
        let _ = (call, step, answer);
    }
    /// What the model writes while one ask goes on, as it comes; it ends with the ask. Nothing
    /// is shown by default.
    fn hear(&self, hearing: Hearing) -> impl Future<Output = ()> + Send {
        drop(hearing);
        async {}
    }
    /// The ask's answer, after everything it wrote was heard ([`Self::hear`]).
    fn heard(&self, response: &ModelResponse) -> impl Future<Output = ()> + Send {
        let _ = response;
        async {}
    }
    /// What the turn ends with when its model gave no answer for `why`, the conversation being
    /// `messages` by then: `why` itself by default.
    fn left_off(&self, why: String, messages: &[Message]) -> String {
        let _ = messages;
        why
    }
    /// The turn's model calls cost `total` millionths of the currency by now.
    fn spent(&self, total: u64) {
        let _ = total;
    }
    /// Answer `call` when it is one of the caller's own tools ([`Asked::own_tools`]); `None` sends
    /// it to the workspace's tools. Every call is asked here first.
    fn own(&self, call: &ToolCall) -> impl Future<Output = Option<Answer>> + Send {
        let _ = call;
        async { None }
    }
    /// What its person wrote since the turn's last step, taken into it; `None` when nothing came.
    ///
    /// # Errors
    /// What came cannot be taken in, in words its person reads: the turn ends with them.
    fn went_on(&self) -> impl Future<Output = Result<Option<WentOn<T>>, String>> + Send {
        async { Ok(None) }
    }
    /// Whether its person wrote while the model answered: the turn goes on with that rather than
    /// answering past it.
    fn waiting(&self) -> bool {
        false
    }
    /// Called once at the beginning of a round's tool calls batch.
    fn on_round_calls_start(&self) {}
    /// Whether `call` is safe to execute concurrently with adjacent parallelizable calls.
    fn can_run_in_parallel(&self, _call: &ToolCall) -> bool {
        false
    }
    /// If the round's tool calls already produced the turn's final answer, return it to end the
    /// turn without another model round.
    fn finished_by_tools(&self) -> Option<String> {
        None
    }
}

/// What its person wrote while a turn worked, as the turn takes it in.
pub struct WentOn<T> {
    /// What the model is told of it, after [`CAME_SINCE`].
    pub told: String,
    /// Where the turn's tools go on being answered, when what came is someone else's to act for.
    pub tools: Option<T>,
}

/// What one tool call answered, as the model reads it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Answer {
    /// Its words.
    pub text: String,
    /// The pictures it showed, as `(media type, base64)`.
    pub pictures: Vec<(String, String)>,
    /// Whether it failed or was refused.
    pub is_error: bool,
}

impl Answer {
    /// A failure in `text`.
    #[must_use]
    pub fn failed(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            pictures: Vec::new(),
            is_error: true,
        }
    }
}

/// What a turn can use to answer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnMode {
    /// A conversation or job with the tools the caller offers.
    WithTools,
    /// A conversation with history and follow-ups on a model without tools.
    Conversation,
    /// Only the supplied input, without history, follow-ups or tools. An
    /// independent finding must be complete even if silent replies are allowed.
    InputOnly,
}

/// What a turn is asked to do, and its bounds.
#[derive(Clone, Debug)]
pub struct Asked {
    /// What the model is told before everything.
    pub system: String,
    /// The person's request, as the model reads it.
    pub request: String,
    /// Earlier conversation in model roles, ordered before the current request.
    pub history: Vec<Message>,
    /// The caller's own tools beside the workspace's, answered by [`Doing::own`].
    pub own_tools: Vec<ToolDefinition>,
    /// Whether the turn has tools, only conversation, or only its input.
    pub mode: TurnMode,
    /// Whether the model is shown the pictures a tool answers with.
    pub sees: bool,
    /// What the turn may spend, in millionths of the currency; `None` for no limit.
    pub budget: Option<u64>,
    /// The most rounds of tool calls before the turn stops; `None` asks the model for as long
    /// as it calls tools, and only the budget, its person or its answer ends the turn.
    pub most_rounds: Option<usize>,
    /// The most bytes of one tool's words the model is handed; past it the answer says to ask
    /// for less.
    pub result_bytes: usize,
    /// The most tokens one answer may take.
    pub output_tokens: u32,
    /// The most characters the conversation keeps before old answers give way.
    pub context_chars: usize,
    /// Optional lower character target for hysteresis compaction; defaults to 60% of `context_chars`.
    pub compact_low_chars: Option<usize>,
    /// Whether an empty response ends cleanly without re-prompting for words.
    pub allow_silent: bool,
    /// How long one round of the model may take.
    pub round_time: Duration,
    /// What names this turn's rounds to the model's meter.
    pub key: String,
}

impl Asked {
    /// `request` under `system`, with the bounds most turns keep.
    #[must_use]
    pub fn new(system: impl Into<String>, request: impl Into<String>) -> Self {
        Self {
            system: system.into(),
            request: request.into(),
            history: Vec::new(),
            own_tools: Vec::new(),
            mode: TurnMode::WithTools,
            sees: false,
            budget: None,
            most_rounds: Some(40),
            result_bytes: MOST_RESULT_BYTES,
            output_tokens: 8_192,
            context_chars: 400_000,
            compact_low_chars: None,
            allow_silent: false,
            round_time: Duration::from_secs(90),
            key: String::new(),
        }
    }

    /// Lower mark compaction targets once `context_chars` is exceeded.
    fn compact_low_mark(&self) -> usize {
        self.compact_low_chars
            .unwrap_or_else(|| compact::default_low_mark(self.context_chars))
    }

    fn input_only(&self) -> bool {
        self.mode == TurnMode::InputOnly
    }

    fn initial_messages(&self) -> Vec<Message> {
        let mut messages = vec![Message::text(Role::System, self.system.clone())];
        if !self.input_only() {
            messages.extend(self.history.iter().cloned());
        }
        messages.push(Message::text(Role::User, self.request.clone()));
        messages
    }
}

/// How a turn ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The model answered the person in these words (empty when a silent turn finished quietly).
    Answered(String),
    /// A bound stopped it; the words say which and what to do.
    Stopped(String),
    /// It could not go on, in words its person reads.
    Failed(String),
    /// Its person stopped it.
    Cancelled,
}

impl Outcome {
    /// Whether the turn ended cleanly with no words to show its person.
    #[must_use]
    pub fn is_silent(&self) -> bool {
        matches!(self, Self::Answered(words) if words.is_empty())
    }
}

/// `text`, at most `most` bytes of it.
#[must_use]
pub fn cut(mut text: String, most: usize) -> String {
    if text.len() > most {
        let end = tilo_actions::text::clip_bytes(&text, most).len();
        text.truncate(end);
        text.push_str("\n…(cut: ask for less)");
    }
    text
}

/// The words of a model's answer.
#[must_use]
pub fn words_of(response: &ModelResponse) -> String {
    response
        .message
        .content
        .iter()
        .filter_map(|content| match content {
            Content::Text { text } => Some(text.as_str()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

struct OutputLimitBudget {
    baseline: u32,
    tokens: u32,
    empty_retries: usize,
}

impl OutputLimitBudget {
    const fn new(baseline: u32) -> Self {
        Self {
            baseline,
            tokens: baseline,
            empty_retries: 0,
        }
    }

    fn retry_after_empty(&mut self) -> bool {
        if self.empty_retries > 0 {
            return false;
        }
        self.empty_retries = self.empty_retries.saturating_add(1);
        self.tokens = self
            .tokens
            .saturating_mul(2)
            .clamp(MIN_RETRY_OUTPUT_TOKENS, MAX_RETRY_OUTPUT_TOKENS)
            .max(self.tokens)
            .max(self.baseline);
        true
    }

    fn rounds_exhausted(&self, most_rounds: Option<usize>, round: usize) -> bool {
        most_rounds.is_some_and(|most| round >= most.saturating_add(self.empty_retries))
    }

    fn request(
        &self,
        asked: &Asked,
        messages: &mut [Message],
        tools: &[ToolDefinition],
    ) -> Result<ModelRequest, Outcome> {
        if asked.input_only() {
            // A review needs the full selection. There is no tool to recover missing evidence.
            if messages.iter().map(compact::size).sum::<usize>() > asked.context_chars {
                return Err(Outcome::Stopped(
                    "The selected material exceeds this model's context limit.".to_owned(),
                ));
            }
        } else {
            compact::compact_to(messages, asked.context_chars, asked.compact_low_mark());
        }
        let tool_choice = if asked.mode == TurnMode::WithTools {
            ToolChoice::Auto
        } else {
            ToolChoice::None
        };
        Ok(ModelRequest {
            messages: messages.to_vec(),
            tools: tools.to_vec(),
            tool_choice,
            max_output_tokens: self.tokens,
        })
    }
}

async fn take_went_on<T: Tools>(
    doing: &impl Doing<T>,
    messages: &mut Vec<Message>,
    moved: &mut Option<T>,
) -> Result<(), String> {
    if let Some(came) = doing.went_on().await? {
        told_since(messages, &came.told);
        if let Some(tools) = came.tools {
            *moved = Some(tools);
        }
    }
    Ok(())
}

fn on_no_calls<T>(
    doing: &impl Doing<T>,
    asked: &Asked,
    response: &ModelResponse,
    asked_for_words: &mut bool,
    messages: &mut Vec<Message>,
) -> Option<Outcome> {
    if doing.stopped() {
        return Some(Outcome::Cancelled);
    }
    if !asked.input_only() && doing.waiting() {
        // Its person wrote while it answered: it goes on with that, not past it.
        return None;
    }
    let mut words = words_of(response);
    if asked.input_only() {
        // Some local models put a reasoning block into the text channel.
        // Neither an unfinished block nor its contents belong in a receipt.
        if let Some(reasoning) = words.strip_prefix("<think>") {
            let Some((_, visible)) = reasoning.split_once("</think>") else {
                return Some(Outcome::Stopped(REVIEW_TRUNCATED.to_owned()));
            };
            words = visible.trim().to_owned();
        }
        if words.contains("<think>") || words.contains("</think>") {
            return Some(Outcome::Stopped(REVIEW_TRUNCATED.to_owned()));
        }
    }
    if words.is_empty() && asked.input_only() && *asked_for_words {
        return Some(Outcome::Stopped(REVIEW_EMPTY.to_owned()));
    }
    if words.is_empty() && (asked.input_only() || !asked.allow_silent) && !*asked_for_words {
        *asked_for_words = true;
        messages.push(Message::text(Role::User, SAY_WHAT_YOU_DID.to_owned()));
        return None;
    }
    Some(Outcome::Answered(words))
}

/// Work on `asked` with `model` through `answering`'s tools until the model answers, a bound
/// stops it or its person does: how it ended, and what its model calls cost.
pub async fn work<T, M, D>(
    answering: &T,
    model: Arc<Mutex<M>>,
    asked: &Asked,
    doing: &D,
) -> (Outcome, u64)
where
    T: Tools,
    M: Model + 'static,
    D: Doing<T>,
{
    let tools = match listed(answering, asked).await {
        Ok(tools) => tools,
        Err(why) => return (Outcome::Failed(why), 0),
    };
    let mut messages = asked.initial_messages();
    let mut cost = 0u64;
    let mut asked_for_words = false;
    let mut unusable = 0usize;
    let mut output_limit = OutputLimitBudget::new(asked.output_tokens);
    // Where the turn's tools are answered once what its person wrote since moved it.
    let mut moved: Option<T> = None;
    for round in 0.. {
        if output_limit.rounds_exhausted(asked.most_rounds, round) {
            break;
        }
        if doing.stopped() {
            return (Outcome::Cancelled, cost);
        }
        if !asked.input_only()
            && let Err(why) = take_went_on(doing, &mut messages, &mut moved).await
        {
            return (Outcome::Failed(why), cost);
        }
        if asked.budget.is_some_and(|budget| cost >= budget) {
            return (Outcome::Stopped(SPENDING_LIMIT_REACHED.to_owned()), cost);
        }
        let request = match output_limit.request(asked, &mut messages, &tools) {
            Ok(request) => request,
            Err(stopped) => return (stopped, cost),
        };
        let key = format!("{}:{round}", asked.key);
        let response =
            match hearing::ask(&model, request, key, later(asked.round_time), doing).await {
                Ok(response) => response,
                Err(_) if doing.stopped() => return (Outcome::Cancelled, cost),
                Err(why) => return (Outcome::Failed(doing.left_off(why, &messages)), cost),
            };
        if response.cost_micros > 0 {
            cost = cost.saturating_add(response.cost_micros);
            doing.spent(cost);
        }
        if asked.input_only() && doing.stopped() {
            return (Outcome::Cancelled, cost);
        }
        let calls = match read(&response, unusable, asked.mode) {
            Read::Calls(calls) => calls,
            Read::OutputLimitEmpty if output_limit.retry_after_empty() => {
                messages.push(Message::text(Role::User, OUTPUT_LIMIT_RETRY));
                continue;
            }
            Read::OutputLimitEmpty => {
                return (Outcome::Stopped(OUTPUT_LIMIT_EMPTY.to_owned()), cost);
            }
            Read::Again(why) => {
                unusable = unusable.saturating_add(1);
                messages.push(Message::text(Role::User, why));
                continue;
            }
            Read::Ended(outcome) => return (outcome, cost),
        };
        unusable = 0;
        messages.push(response.message.clone());
        if calls.is_empty() {
            if let Some(outcome) =
                on_no_calls(doing, asked, &response, &mut asked_for_words, &mut messages)
            {
                return (outcome, cost);
            }
            continue;
        }
        let answering = moved.as_ref().unwrap_or(answering);
        let Some((results, pictures)) = call_each(answering, calls, asked, doing).await else {
            return (Outcome::Cancelled, cost);
        };
        messages.push(results);
        if !pictures.is_empty() {
            messages.push(shown(pictures));
        } else if !doing.stopped()
            && !doing.waiting()
            && let Some(words) = doing.finished_by_tools()
        {
            return (Outcome::Answered(words), cost);
        }
    }
    // A summary of work so far is not a finding. Do not spend another round on one.
    if asked.input_only() {
        return (Outcome::Stopped(REVIEW_EMPTY.to_owned()), cost);
    }
    said_where_it_got(
        &model,
        asked,
        doing,
        messages,
        tools,
        cost,
        output_limit.tokens,
    )
    .await
}

/// The tools the model is offered: `answering`'s and the caller's own, or why there are none.
async fn listed<T: Tools>(answering: &T, asked: &Asked) -> Result<Vec<ToolDefinition>, String> {
    if asked.mode != TurnMode::WithTools {
        return Ok(Vec::new());
    }
    // Boxed: where the tools are answered is the caller's, and its futures stay out of the turn's.
    let mut tools = tokio::time::timeout(TOOL_TIME, Box::pin(answering.list()))
        .await
        .map_err(|_| "the agent's tools did not say what they are in time".to_owned())??;
    tools.extend(asked.own_tools.iter().cloned());
    Ok(tools)
}

/// Out of rounds, it may well have finished: it is asked once more, with no tools, to say what
/// it did, rather than its person being told only that it stopped.
async fn said_where_it_got<T, M: Model + 'static>(
    model: &Arc<Mutex<M>>,
    asked: &Asked,
    doing: &impl Doing<T>,
    mut messages: Vec<Message>,
    tools: Vec<ToolDefinition>,
    mut cost: u64,
    max_output_tokens: u32,
) -> (Outcome, u64) {
    if doing.stopped() {
        return (Outcome::Cancelled, cost);
    }
    messages.push(Message::text(Role::User, OUT_OF_STEPS.to_owned()));
    compact::compact_to(&mut messages, asked.context_chars, asked.compact_low_mark());
    let request = ModelRequest {
        messages,
        tools,
        tool_choice: ToolChoice::None,
        max_output_tokens,
    };
    let key = format!("{}:last", asked.key);
    let (said, hit_output_limit) =
        match hearing::ask(model, request, key, later(asked.round_time), doing).await {
            Ok(response) => {
                cost = cost.saturating_add(response.cost_micros);
                doing.spent(cost);
                (
                    words_of(&response),
                    response.stop_reason == StopReason::OutputLimit,
                )
            }
            Err(_) if doing.stopped() => return (Outcome::Cancelled, cost),
            Err(_) => (String::new(), false),
        };
    let said = if said.is_empty() {
        let fallback = if hit_output_limit {
            OUTPUT_LIMIT_EMPTY
        } else {
            STOPPED_UNFINISHED
        };
        fallback.to_owned()
    } else {
        said
    };
    (Outcome::Stopped(said), cost)
}

/// Tell the model what its person wrote since its last step: beside their last words when the
/// conversation ends with them, else as words of their own.
fn told_since(messages: &mut Vec<Message>, came: &str) {
    let told = format!("{CAME_SINCE}\n\n{came}");
    match messages.last_mut() {
        Some(last) if matches!(last.role, Role::User) => {
            last.content.push(Content::Text { text: told });
        }
        _ => messages.push(Message::text(Role::User, told)),
    }
}

/// What a round's answer comes to.
enum Read {
    /// The calls it makes, none when it answered in words.
    Calls(Vec<ToolCall>),
    /// The answer hit `StopReason::OutputLimit` with no tool calls and no visible words.
    OutputLimitEmpty,
    /// It could not be used: the model is told this and asked again.
    Again(String),
    /// The turn ends with it.
    Ended(Outcome),
}

/// Read `response`, the `unusable`th answer in a row that could not be used before it.
fn read(response: &ModelResponse, unusable: usize, mode: TurnMode) -> Read {
    let input_only = mode == TurnMode::InputOnly;
    // Refuse even malformed or truncated calls before the ordinary retry prompt can
    // encourage another one. Some providers send tool blocks with an EndTurn marker.
    if mode != TurnMode::WithTools
        && (response.stop_reason == StopReason::ToolCalls
            || response
                .message
                .content
                .iter()
                .any(|block| matches!(block, Content::ToolCall(_) | Content::ToolResult(_))))
    {
        let why = if input_only {
            "An independent review cannot call tools."
        } else {
            "The selected model cannot call tools."
        };
        return Read::Ended(Outcome::Failed(why.to_owned()));
    }
    if response.stop_reason == StopReason::OutputLimit && !has_calls(response) {
        let words = words_of(response);
        return if words.is_empty() {
            Read::OutputLimitEmpty
        } else if input_only {
            Read::Ended(Outcome::Stopped(REVIEW_TRUNCATED.to_owned()))
        } else {
            Read::Ended(Outcome::Answered(words))
        };
    }
    match response.tool_calls() {
        Ok(calls) => Read::Calls(calls.into_iter().cloned().collect()),
        Err(why) if !input_only && unusable < MOST_UNUSABLE => Read::Again(format!(
            "{UNUSABLE}: {}. Answer again, shorter: call the tools you need, or say your answer.",
            why.message
        )),
        Err(why) => Read::Ended(Outcome::Failed(format!(
            "My model's answer was not usable: {}",
            why.message
        ))),
    }
}

/// The message showing a model that sees the `pictures` the tools answered with.
fn shown(pictures: Vec<(String, String)>) -> Message {
    Message {
        role: Role::User,
        content: std::iter::once(Content::Text {
            text: "The pictures the tools answered with:".to_owned(),
        })
        .chain(
            pictures
                .into_iter()
                .map(|(media_type, base64)| Content::Image { media_type, base64 }),
        )
        .collect(),
    }
}

/// Whether `response` carries a tool call, read or not.
fn has_calls(response: &ModelResponse) -> bool {
    response
        .message
        .content
        .iter()
        .any(|content| matches!(content, Content::ToolCall(_)))
}

enum JoinState<F: Future> {
    Pending(std::pin::Pin<Box<F>>),
    Done(Option<F::Output>),
}

async fn join_all<F: Future>(futures: Vec<F>) -> Vec<F::Output> {
    let mut states: Vec<JoinState<F>> = futures
        .into_iter()
        .map(|f| JoinState::Pending(Box::pin(f)))
        .collect();
    std::future::poll_fn(|cx| {
        let mut done = true;
        for state in &mut states {
            if let JoinState::Pending(fut) = state {
                match fut.as_mut().poll(cx) {
                    std::task::Poll::Ready(out) => *state = JoinState::Done(Some(out)),
                    std::task::Poll::Pending => done = false,
                }
            }
        }
        if done {
            std::task::Poll::Ready(
                states
                    .iter_mut()
                    .filter_map(|state| match state {
                        JoinState::Done(out) => out.take(),
                        JoinState::Pending(_) => None,
                    })
                    .collect(),
            )
        } else {
            std::task::Poll::Pending
        }
    })
    .await
}

async fn run_one_call<T: Tools>(
    answering: &T,
    call: &ToolCall,
    step: Step,
    asked: &Asked,
    doing: &impl Doing<T>,
) -> Answer {
    let work = async {
        let mut answer = match doing.own(call).await {
            Some(answer) => answer,
            None => tokio::time::timeout(
                TOOL_TIME,
                Box::pin(answering.call(&call.name, call.input.clone())),
            )
            .await
            .unwrap_or_else(|_| Answer::failed(format!("{} did not answer in time", call.name))),
        };
        answer.text = cut(std::mem::take(&mut answer.text), asked.result_bytes);
        answer
    };
    doing.carry_out(call, step, work).await
}

/// Run the calls one round made, batching adjacent parallelizable calls while preserving order:
/// the message answering them, and the pictures they showed a model that sees. `None` when the
/// person stopped the turn.
async fn call_each<T: Tools>(
    answering: &T,
    calls: Vec<ToolCall>,
    asked: &Asked,
    doing: &impl Doing<T>,
) -> Option<(Message, Vec<(String, String)>)> {
    let mut results = Vec::with_capacity(calls.len());
    let mut shown = Vec::new();
    let of = calls.len();
    let mut idx = 0usize;
    doing.on_round_calls_start();
    while idx < of {
        if doing.stopped() {
            return None;
        }
        let mut end = idx.saturating_add(1);
        if calls
            .get(idx)
            .is_some_and(|call| doing.can_run_in_parallel(call))
        {
            while calls
                .get(end)
                .is_some_and(|call| doing.can_run_in_parallel(call))
            {
                end = end.saturating_add(1);
            }
        }
        for nth in idx..end {
            if let Some(call) = calls.get(nth) {
                doing.calling(call, Step { nth, of }).await;
            }
        }
        let answers = if end.saturating_sub(idx) >= 2 {
            join_all(
                (idx..end)
                    .filter_map(|nth| {
                        calls.get(nth).map(|call| {
                            run_one_call(answering, call, Step { nth, of }, asked, doing)
                        })
                    })
                    .collect(),
            )
            .await
        } else if let Some(call) = calls.get(idx) {
            vec![run_one_call(answering, call, Step { nth: idx, of }, asked, doing).await]
        } else {
            Vec::new()
        };
        for (offset, answer) in answers.into_iter().enumerate() {
            let nth = idx.saturating_add(offset);
            if let Some(call) = calls.get(nth) {
                doing.called(call, Step { nth, of }, &answer);
                logged(call, &answer);
                record_tool_result(call, &answer, asked.sees, &mut shown, &mut results);
            }
        }
        idx = end;
    }
    Some((
        Message {
            role: Role::Tool,
            content: results,
        },
        shown,
    ))
}

fn record_tool_result(
    call: &ToolCall,
    answer: &Answer,
    sees: bool,
    shown: &mut Vec<(String, String)>,
    results: &mut Vec<Content>,
) {
    if sees {
        let headroom = MOST_PICTURES.saturating_sub(shown.len());
        shown.extend(answer.pictures.iter().take(headroom).cloned());
    }
    let mut content = answer.text.clone();
    if !answer.pictures.is_empty() && !sees {
        content.push_str("\n(a picture this model cannot see)");
    }
    results.push(Content::ToolResult(ToolResult {
        call_id: call.id.clone(),
        content,
        is_error: answer.is_error,
    }));
}

/// Say in the log what `call` came to: its tool and each argument by its name and the bytes of
/// its value, which is where making a refused call again by hand begins; of a refusal its
/// sentence without anything the call wrote, and of an answer its size. No value of an argument
/// and nothing of an answer stands in a line, at any level ([`logged`]).
fn logged(call: &ToolCall, answer: &Answer) {
    let tool = logged::offered_name(&call.name);
    let arguments = logged::arguments(&call.input);
    if answer.is_error {
        let said = logged::refusal(&answer.text, &call.input);
        tracing::info!(%tool, %arguments, %said, "an agent's tool was refused or failed");
    } else {
        tracing::debug!(%tool, %arguments, answered_bytes = answer.text.len(), "an agent used a tool");
    }
}

/// `wait` from now, or now when that is past what a clock reads.
fn later(wait: Duration) -> Instant {
    let now = Instant::now();
    now.checked_add(wait).unwrap_or(now)
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod silent_and_output_limit_tests {
    use std::collections::VecDeque;
    use std::sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};

    use agent_provider_config::protocol::{
        Content, Message, ModelRequest, ModelResponse, Role, StopReason, ToolCall, ToolChoice,
        ToolDefinition, Usage,
    };
    use serde_json::{Value, json};
    use tilo_lock::MutexRecover as _;

    use super::{
        Answer, Asked, Doing, MIN_RETRY_OUTPUT_TOKENS, Model, OUTPUT_LIMIT_EMPTY,
        OUTPUT_LIMIT_RETRY, Outcome, REVIEW_EMPTY, REVIEW_TRUNCATED, STOPPED_UNFINISHED, Tools,
        TurnMode, compact, work,
    };

    struct StubTools(String);
    impl Tools for StubTools {
        async fn list(&self) -> Result<Vec<ToolDefinition>, String> {
            Ok(vec![ToolDefinition {
                name: "tilo_ls".into(),
                description: "List".into(),
                input_schema: json!({"type": "object"}),
            }])
        }
        async fn call(&self, _: &str, _: Value) -> Answer {
            Answer {
                text: self.0.clone(),
                pictures: Vec::new(),
                is_error: false,
            }
        }
    }

    struct StubDoing;
    impl Doing<StubTools> for StubDoing {
        fn stopped(&self) -> bool {
            false
        }
    }

    struct ScriptedModel {
        responses: VecDeque<ModelResponse>,
        asked: Arc<Mutex<Vec<ModelRequest>>>,
    }
    impl Model for ScriptedModel {
        fn turn(
            &mut self,
            req: &ModelRequest,
            _: &str,
            _: Instant,
        ) -> Result<ModelResponse, String> {
            self.asked.lock_recover().push(req.clone());
            self.responses
                .pop_front()
                .ok_or_else(|| "script exhausted".to_owned())
        }
    }

    fn resp(content: Vec<Content>, stop_reason: StopReason) -> ModelResponse {
        ModelResponse {
            message: Message {
                role: Role::Assistant,
                content,
            },
            stop_reason,
            usage: Usage::default(),
            cost_micros: 10,
        }
    }
    fn text_resp(text: &str) -> ModelResponse {
        resp(
            vec![Content::Text { text: text.into() }],
            StopReason::EndTurn,
        )
    }
    fn call_resp(id: &str) -> ModelResponse {
        resp(
            vec![Content::ToolCall(ToolCall {
                id: id.into(),
                name: "tilo_ls".into(),
                input: json!({}),
                extra_content: None,
            })],
            StopReason::ToolCalls,
        )
    }
    fn reasoning_limit() -> ModelResponse {
        resp(
            vec![Content::Reasoning {
                text: "thinking".into(),
                extra_content: None,
            }],
            StopReason::OutputLimit,
        )
    }

    async fn run_turn(
        reply: impl Into<String>,
        responses: impl Into<VecDeque<ModelResponse>>,
        turn: &Asked,
    ) -> (Outcome, u64, Vec<ModelRequest>) {
        let asked = Arc::new(Mutex::new(Vec::new()));
        let (out, cost) = work(
            &StubTools(reply.into()),
            Arc::new(Mutex::new(ScriptedModel {
                responses: responses.into(),
                asked: Arc::clone(&asked),
            })),
            turn,
            &StubDoing,
        )
        .await;
        (out, cost, asked.lock_recover().clone())
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_text_only_conversation_keeps_history_but_cannot_call_tools() {
        let previous = Message::text(Role::Assistant, "You chose the green one.");
        let turn = Asked {
            mode: TurnMode::Conversation,
            history: vec![previous.clone()],
            own_tools: vec![ToolDefinition {
                name: "other".into(),
                description: "A tool supplied by the caller".into(),
                input_schema: json!({"type":"object"}),
            }],
            ..Asked::new("A conversation", "Which colour did I choose?")
        };
        let (out, _, requests) = run_turn("", [text_resp("Green.")], &turn).await;
        assert_eq!(out, Outcome::Answered("Green.".into()));
        let [request] = requests.as_slice() else {
            panic!("one answer needs just one call");
        };
        assert_eq!(request.tool_choice, ToolChoice::None);
        assert!(request.tools.is_empty());
        assert_eq!(request.messages[1], previous);

        let mut disguised = call_resp("2");
        disguised.stop_reason = StopReason::EndTurn;
        disguised.message.content.push(Content::Text {
            text: "Done.".into(),
        });
        for response in [call_resp("1"), disguised, call_resp("")] {
            let (out, cost, requests) = run_turn("", [response], &turn).await;
            assert!(matches!(out, Outcome::Failed(ref why) if why.contains("cannot call tools")));
            assert_eq!(cost, 10);
            assert_eq!(requests.len(), 1);
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_independent_review_refuses_an_unoffered_call() {
        struct Guarded;
        impl Tools for Guarded {
            async fn list(&self) -> Result<Vec<ToolDefinition>, String> {
                panic!("a review must not discover live tools");
            }

            async fn call(&self, _: &str, _: Value) -> Answer {
                panic!("a review must not invoke a workspace tool");
            }
        }
        impl Doing<Guarded> for Guarded {
            fn stopped(&self) -> bool {
                false
            }

            async fn own(&self, _: &ToolCall) -> Option<Answer> {
                panic!("a review must not invoke the caller's tools");
            }

            async fn went_on(&self) -> Result<Option<super::WentOn<Guarded>>, String> {
                panic!("a review must not fetch new context");
            }
        }
        let review = Asked {
            mode: TurnMode::InputOnly,
            history: vec![Message::text(
                Role::Assistant,
                "Another reviewer's conclusion",
            )],
            own_tools: vec![ToolDefinition {
                name: "other".into(),
                description: "A tool supplied by the caller".into(),
                input_schema: json!({"type":"object"}),
            }],
            ..Asked::new("Independent review", "Check the evidence")
        };
        let disguised = resp(
            vec![
                Content::Text {
                    text: "Done.".into(),
                },
                Content::ToolCall(ToolCall {
                    id: "2".into(),
                    name: "other".into(),
                    input: json!({}),
                    extra_content: None,
                }),
            ],
            StopReason::EndTurn,
        );
        for response in [call_resp("1"), disguised, call_resp("")] {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let model = ScriptedModel {
                responses: VecDeque::from([response]),
                asked: Arc::clone(&asked),
            };
            let (out, cost) = work(&Guarded, Arc::new(Mutex::new(model)), &review, &Guarded).await;
            assert!(matches!(out, Outcome::Failed(ref why) if why.contains("cannot call tools")));
            assert_eq!(cost, 10);
            let requests = asked.lock_recover().clone();
            let [request] = requests.as_slice() else {
                panic!("the review has just one round");
            };
            assert_eq!(request.tool_choice, ToolChoice::None);
            assert!(request.tools.is_empty());
            assert_eq!(request.messages.len(), 2, "no earlier conversation");
        }
        let (out, _, _) = run_turn("", [text_resp("The evidence disagrees.")], &review).await;
        assert_eq!(out, Outcome::Answered("The evidence disagrees.".into()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn an_independent_finding_needs_a_complete_visible_answer() {
        let review = Asked {
            mode: TurnMode::InputOnly,
            allow_silent: true,
            ..Asked::new("Independent review", "Check the evidence")
        };
        let mut truncated = text_resp("The evidence suggests");
        truncated.stop_reason = StopReason::OutputLimit;
        for (script, expected, spent) in [
            (
                vec![text_resp("<think>internal</think>\nFinished.")],
                Outcome::Answered("Finished.".to_owned()),
                10,
            ),
            (
                vec![text_resp("<think>unfinished")],
                Outcome::Stopped(REVIEW_TRUNCATED.to_owned()),
                10,
            ),
            (
                vec![text_resp(" "), text_resp("\n\t")],
                Outcome::Stopped(REVIEW_EMPTY.to_owned()),
                20,
            ),
            (
                vec![truncated.clone()],
                Outcome::Stopped(REVIEW_TRUNCATED.to_owned()),
                10,
            ),
            (
                vec![reasoning_limit(), truncated.clone()],
                Outcome::Stopped(REVIEW_TRUNCATED.to_owned()),
                20,
            ),
            (
                vec![text_resp(""), text_resp("A complete finding.")],
                Outcome::Answered("A complete finding.".into()),
                20,
            ),
        ] {
            let (out, cost, requests) = run_turn("", script, &review).await;
            assert_eq!((out, cost), (expected, spent));
            assert!(
                requests
                    .iter()
                    .all(|r| r.tool_choice == ToolChoice::None && r.tools.is_empty())
            );
        }
        let mut missing_call = text_resp("A call will follow");
        let narrow = Asked {
            mode: TurnMode::InputOnly,
            context_chars: 12,
            ..Asked::new("Independent review", "More than will fit")
        };
        let (out, cost, calls) = run_turn("", [], &narrow).await;
        assert!(matches!(out, Outcome::Stopped(_)));
        assert_eq!(cost, 0);
        assert!(calls.is_empty());
        missing_call.stop_reason = StopReason::ToolCalls;
        let mut declined = text_resp("Declined");
        declined.stop_reason = StopReason::Refusal;
        for response in [missing_call, declined] {
            let (out, cost, _) = run_turn("", [response], &review).await;
            assert!(matches!(out, Outcome::Failed(_)));
            assert_eq!(cost, 10);
        }
        let ordinary = Asked::new("s", "r");
        let (out, _, _) = run_turn("", [truncated], &ordinary).await;
        assert_eq!(out, Outcome::Answered("The evidence suggests".into()));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn silent_compaction_output_limit_and_wrap_up_rules() {
        let def = Asked::new("s", "r");
        assert!(
            !def.allow_silent
                && def.compact_low_chars.is_none()
                && def.compact_low_mark() == 240_000
        );
        let silent = Asked {
            allow_silent: true,
            ..Asked::new("s", "wake")
        };
        for (script, want, want_silent, want_cost, want_reqs) in [
            (
                vec![resp(Vec::new(), StopReason::EndTurn), text_resp("unused")],
                "",
                true,
                10,
                1,
            ),
            (vec![text_resp(" \n\t ")], "", true, 10, 1),
            (
                vec![call_resp("1"), resp(Vec::new(), StopReason::EndTurn)],
                "",
                true,
                20,
                2,
            ),
            (vec![text_resp("Sent.")], "Sent.", false, 10, 1),
        ] {
            let (out, cost, reqs) = run_turn("ok", script, &silent).await;
            assert_eq!(
                (out.clone(), out.is_silent(), cost, reqs.len()),
                (
                    Outcome::Answered(want.into()),
                    want_silent,
                    want_cost,
                    want_reqs
                )
            );
        }
        let compact_turn = Asked {
            context_chars: 7_000,
            compact_low_chars: Some(4_500),
            ..Asked::new("s", "r")
        };
        let (out, _, reqs) = run_turn(
            "a".repeat(2_000),
            [
                call_resp("1"),
                call_resp("2"),
                call_resp("3"),
                call_resp("4"),
                text_resp("done"),
            ],
            &compact_turn,
        )
        .await;
        let contents: Vec<&str> = reqs
            .last()
            .unwrap()
            .messages
            .iter()
            .filter(|m| matches!(m.role, Role::Tool))
            .filter_map(|m| match m.content.first() {
                Some(Content::ToolResult(r)) => Some(r.content.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(
            (
                out,
                contents[0],
                contents[1],
                contents[2].len(),
                contents[3].len()
            ),
            (
                Outcome::Answered("done".into()),
                compact::LEFT_OUT,
                compact::LEFT_OUT,
                2_000,
                2_000
            )
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn output_limit_and_wrap_up_rules() {
        let asked = |rounds, output_tokens| Asked {
            most_rounds: Some(rounds),
            output_tokens,
            ..Asked::new("s", "hi")
        };
        let (out, cost, reqs) = run_turn(
            "ok",
            [reasoning_limit(), text_resp("Reply.")],
            &asked(1, 4_096),
        )
        .await;
        assert_eq!(
            (
                out,
                cost,
                reqs[0].max_output_tokens,
                reqs[1].max_output_tokens,
                reqs[1].messages.last()
            ),
            (
                Outcome::Answered("Reply.".into()),
                20,
                4_096,
                8_192,
                Some(&Message::text(Role::User, OUTPUT_LIMIT_RETRY))
            )
        );
        for (cap, second, want_bumped) in [
            (
                512,
                resp(
                    vec![Content::Text {
                        text: " \n ".into(),
                    }],
                    StopReason::OutputLimit,
                ),
                MIN_RETRY_OUTPUT_TOKENS,
            ),
            (24_576, reasoning_limit(), 24_576),
        ] {
            let (out, _, reqs) = run_turn("ok", [reasoning_limit(), second], &asked(2, cap)).await;
            assert_eq!(
                (out, reqs[1].max_output_tokens),
                (Outcome::Stopped(OUTPUT_LIMIT_EMPTY.to_owned()), want_bumped)
            );
        }
        for (script, want_stop, want_tokens) in [
            (
                vec![call_resp("1"), resp(Vec::new(), StopReason::EndTurn)],
                STOPPED_UNFINISHED,
                4_096,
            ),
            (
                vec![reasoning_limit(), call_resp("1"), reasoning_limit()],
                OUTPUT_LIMIT_EMPTY,
                8_192,
            ),
        ] {
            let (out, _, reqs) = run_turn("ok", script, &asked(1, 4_096)).await;
            let last = reqs.last().unwrap();
            assert_eq!(
                (out, last.tool_choice, last.max_output_tokens),
                (
                    Outcome::Stopped(want_stop.to_owned()),
                    ToolChoice::None,
                    want_tokens
                )
            );
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn finished_by_tools_and_parallel_read_ordering() {
        struct FlexDoing {
            reply: Option<String>,
            set_wait: bool,
            set_stop: bool,
            waiting: AtomicBool,
            stopped: AtomicBool,
        }
        impl Doing<StubTools> for FlexDoing {
            fn stopped(&self) -> bool {
                self.stopped.load(Ordering::SeqCst)
            }
            fn waiting(&self) -> bool {
                self.waiting.load(Ordering::SeqCst)
            }
            fn called(&self, _: &ToolCall, _: super::Step, _: &Answer) {
                if self.set_wait {
                    self.waiting.store(true, Ordering::SeqCst);
                }
                if self.set_stop {
                    self.stopped.store(true, Ordering::SeqCst);
                }
            }
            fn finished_by_tools(&self) -> Option<String> {
                self.reply.clone()
            }
            async fn went_on(&self) -> Result<Option<super::WentOn<StubTools>>, String> {
                Ok(self
                    .waiting
                    .swap(false, Ordering::SeqCst)
                    .then(|| super::WentOn {
                        told: "also X".into(),
                        tools: None,
                    }))
            }
        }
        for (set_wait, set_stop, want_out, want_reqs) in [
            (false, false, Outcome::Answered("Done.".into()), 1),
            (true, false, Outcome::Answered("R2.".into()), 2),
            (false, true, Outcome::Cancelled, 1),
        ] {
            let asked = Arc::new(Mutex::new(Vec::new()));
            let doing = FlexDoing {
                reply: Some("Done.".into()),
                set_wait,
                set_stop,
                waiting: AtomicBool::new(false),
                stopped: AtomicBool::new(false),
            };
            let (out, _) = work(
                &StubTools("ok".into()),
                Arc::new(Mutex::new(ScriptedModel {
                    responses: VecDeque::from([call_resp("1"), text_resp("R2.")]),
                    asked: Arc::clone(&asked),
                })),
                &Asked::new("s", "r"),
                &doing,
            )
            .await;
            assert_eq!((out, asked.lock_recover().len()), (want_out, want_reqs));
        }
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn parallel_read_ordering() {
        struct TimedTools {
            in_flight: AtomicUsize,
            max_par: AtomicUsize,
            events: Mutex<Vec<String>>,
        }
        impl Tools for TimedTools {
            async fn list(&self) -> Result<Vec<ToolDefinition>, String> {
                Ok(Vec::new())
            }
            async fn call(&self, name: &str, args: Value) -> Answer {
                let id = args["id"].as_str().unwrap_or(name).to_owned();
                let n = self.in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                self.max_par.fetch_max(n, Ordering::SeqCst);
                self.events.lock_recover().push(format!("start:{id}"));
                tokio::time::sleep(Duration::from_millis(if name == "read" { 60 } else { 15 }))
                    .await;
                self.events.lock_recover().push(format!("end:{id}"));
                self.in_flight.fetch_sub(1, Ordering::SeqCst);
                Answer {
                    text: format!("res:{id}"),
                    pictures: Vec::new(),
                    is_error: false,
                }
            }
        }
        struct ParDoing(AtomicUsize);
        impl Doing<TimedTools> for ParDoing {
            fn stopped(&self) -> bool {
                false
            }
            fn on_round_calls_start(&self) {
                self.0.fetch_add(1, Ordering::SeqCst);
            }
            fn can_run_in_parallel(&self, call: &ToolCall) -> bool {
                call.name == "read"
            }
        }
        let tools = TimedTools {
            in_flight: AtomicUsize::new(0),
            max_par: AtomicUsize::new(0),
            events: Mutex::new(Vec::new()),
        };
        let doing = ParDoing(AtomicUsize::new(0));
        let mk = |id: &str, name: &str, tag: &str| ToolCall {
            id: id.into(),
            name: name.into(),
            input: json!({"id": tag}),
            extra_content: None,
        };
        let (msg, _) = super::call_each(
            &tools,
            vec![
                mk("c1", "read", "r1"),
                mk("c2", "read", "r2"),
                mk("c3", "write", "w1"),
                mk("c4", "read", "r3"),
                mk("c5", "read", "r4"),
            ],
            &Asked::new("s", "r"),
            &doing,
        )
        .await
        .unwrap();
        let ordered: Vec<(String, String)> = msg
            .content
            .into_iter()
            .filter_map(|c| match c {
                Content::ToolResult(r) => Some((r.call_id, r.content)),
                _ => None,
            })
            .collect();
        assert_eq!(
            (
                doing.0.load(Ordering::SeqCst),
                tools.max_par.load(Ordering::SeqCst) >= 2,
                ordered
            ),
            (
                1,
                true,
                [
                    ("c1", "res:r1"),
                    ("c2", "res:r2"),
                    ("c3", "res:w1"),
                    ("c4", "res:r3"),
                    ("c5", "res:r4")
                ]
                .map(|(a, b)| (a.into(), b.into()))
                .to_vec()
            )
        );
        let ev = tools.events.lock_recover().clone();
        let pos = |label: &str| ev.iter().position(|e| e == label).unwrap();
        assert!(
            pos("end:r1") < pos("start:w1")
                && pos("end:r2") < pos("start:w1")
                && pos("end:w1") < pos("start:r3")
                && pos("end:w1") < pos("start:r4")
        );
    }
}
