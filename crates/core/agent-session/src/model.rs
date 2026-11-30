//! What carries the model turns of the agents a host runs for the people they act for ([`PlanTurns`]),
//! holding its credential: its callers see requests and responses only.

use std::cell::RefCell;
use std::time::Instant;

use agent_provider_config::protocol::{
    ModelError, ModelRequest, ModelResponse, StopReason, StreamEvent, Usage,
};
use serde::{Deserialize, Deserializer, Serialize};

/// Category of work that triggered a model call, for per-cause usage accounting.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(from = "WireCauseKind", into = "WireCauseKind")]
pub enum CauseKind {
    #[default]
    Turn,
    Event,
    Look,
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WireCauseKind {
    Turn,
    Event,
    Look,
    Reflection,
    Shadow,
}

impl From<WireCauseKind> for CauseKind {
    fn from(wire: WireCauseKind) -> Self {
        match wire {
            WireCauseKind::Turn => Self::Turn,
            WireCauseKind::Event => Self::Event,
            WireCauseKind::Look | WireCauseKind::Reflection | WireCauseKind::Shadow => Self::Look,
        }
    }
}

impl From<CauseKind> for WireCauseKind {
    fn from(kind: CauseKind) -> Self {
        match kind {
            CauseKind::Turn => Self::Turn,
            CauseKind::Event => Self::Event,
            CauseKind::Look => Self::Look,
        }
    }
}

/// Metadata attributing a model call to a turn, event, or background look.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CallCause {
    #[serde(default)]
    pub kind: CauseKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_id: Option<String>,
}

impl CallCause {
    #[must_use]
    pub fn turn() -> Self {
        Self {
            kind: CauseKind::Turn,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn event(id: impl Into<String>) -> Self {
        Self {
            kind: CauseKind::Event,
            id: Some(id.into()),
            ..Self::default()
        }
    }

    #[must_use]
    pub fn look() -> Self {
        Self {
            kind: CauseKind::Look,
            ..Self::default()
        }
    }

    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.id = Some(id.into());
        self
    }

    #[must_use]
    pub fn with_name(mut self, name: impl Into<String>) -> Self {
        self.name = Some(name.into());
        self
    }

    #[must_use]
    pub fn with_task_id(mut self, task_id: impl Into<String>) -> Self {
        self.task_id = Some(task_id.into());
        self
    }
}

thread_local! {
    static CURRENT_CAUSE: RefCell<CallCause> = RefCell::new(CallCause::default());
}

/// The active [`CallCause`] on the current thread (defaults to [`CallCause::turn`]).
#[must_use]
pub fn current_call_cause() -> CallCause {
    CURRENT_CAUSE.with(|cell| cell.borrow().clone())
}

/// Run `work` with `cause` installed as the thread-local [`CallCause`], restoring the previous
/// cause on return or unwind.
pub fn with_call_cause<T>(cause: CallCause, work: impl FnOnce() -> T) -> T {
    struct Restore(Option<CallCause>);
    impl Drop for Restore {
        fn drop(&mut self) {
            if let Some(prev) = self.0.take() {
                CURRENT_CAUSE.with(|cell| *cell.borrow_mut() = prev);
            }
        }
    }
    let _guard = Restore(Some(CURRENT_CAUSE.with(|cell| cell.replace(cause))));
    work()
}

fn deserialize_cause<'de, D: Deserializer<'de>>(deserializer: D) -> Result<CallCause, D::Error> {
    Option::<CallCause>::deserialize(deserializer).map(Option::unwrap_or_default)
}

/// Breakdown of prompt/input token cache usage for a recorded model call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputTokensDetails {
    #[serde(default)]
    pub cached_tokens: u64,
    #[serde(default)]
    pub cache_write_tokens: u64,
}

/// Breakdown of completion/output token usage for a recorded model call.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct OutputTokensDetails {
    #[serde(default)]
    pub reasoning_tokens: u64,
}

/// Structured token counts recorded in a [`UsageEntry`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageCounts {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub total_tokens: u64,
    #[serde(default)]
    pub input_tokens_details: InputTokensDetails,
    #[serde(default)]
    pub output_tokens_details: OutputTokensDetails,
}

impl UsageCounts {
    /// Convert protocol-level [`Usage`] counters into structured [`UsageCounts`].
    #[must_use]
    pub const fn from_protocol(usage: &Usage) -> Self {
        Self {
            input_tokens: usage.input_tokens,
            output_tokens: usage.output_tokens,
            total_tokens: usage.total_tokens,
            input_tokens_details: InputTokensDetails {
                cached_tokens: usage.cached_input_tokens,
                cache_write_tokens: usage.cache_write_tokens,
            },
            output_tokens_details: OutputTokensDetails {
                reasoning_tokens: usage.reasoning_tokens,
            },
        }
    }
}

/// One JSONL record written for per-cause model usage accounting.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct UsageEntry {
    pub at_unix_ms: u64,
    pub agent: Option<String>,
    pub model: String,
    pub elapsed_ms: u64,
    pub ok: bool,
    pub error: Option<String>,
    pub usage: Option<UsageCounts>,
    #[serde(default)]
    pub cost_micros: u64,
    #[serde(default, deserialize_with = "deserialize_cause")]
    pub cause: CallCause,
    pub stop_reason: Option<StopReason>,
    pub refusal: Option<String>,
    #[serde(default)]
    pub pictures: usize,
    #[serde(default)]
    pub picture_bytes: usize,
    #[serde(default)]
    pub hedge: bool,
    #[serde(default)]
    pub retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service_tier: Option<String>,
}

/// What answered a turn's calls: the provider as the person named it, and the
/// model's id. A turn keeps it on its reply, so a conversation says which
/// model wrote each answer even after the person switched models.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Answered {
    pub provider: String,
    /// The model's id, as its provider names it.
    pub model: String,
    /// The model as a person reads it, where its provider labels it.
    pub label: String,
}

/// What carries a model's turns, holding the credential.
pub trait PlanTurns: Send {
    /// Answer one turn's `request`. `key` names the turn, the same for
    /// every attempt at it, so a metered endpoint bills it once; `retry`
    /// says this is the turn asked again after its first call was lost to
    /// the network, for the usage log.
    fn turn(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
        retry: bool,
    ) -> Result<ModelResponse, ModelError>;

    /// [`Self::turn`], handing what the model writes to `written` while it writes: the
    /// answer's words as they arrive, for whoever shows the answer growing. Presentation
    /// only: the answer returned is what counts. What carries its turns without anything
    /// to hand on answers whole, and `written` hears nothing.
    fn turn_streaming(
        &mut self,
        request: &ModelRequest,
        key: &str,
        deadline: Instant,
        retry: bool,
        written: &mut (dyn FnMut(StreamEvent) + Send),
    ) -> Result<ModelResponse, ModelError> {
        let _ = written;
        self.turn(request, key, deadline, retry)
    }

    /// The model's name, for the usage log.
    fn model(&self) -> &str;

    /// What answered the last call: a person's own provider and its model,
    /// where the turns are theirs; `None` for a model the server provides itself,
    /// which has no provider of the person's to name.
    fn answered_by(&self) -> Option<Answered> {
        None
    }

    /// Whether the model is shown the pictures a tool answers with. One that
    /// is not reads that it was not shown them.
    fn sees(&self) -> bool {
        false
    }

    /// The most characters of conversation the model reads at once, by what
    /// its descriptor knows of its context: a turn sizes what it keeps to it
    /// rather than to a bound one model's window may not hold. `None` for a
    /// model that says nothing of its window, which then reads the default.
    fn context_chars(&self) -> Option<usize> {
        None
    }

    /// Cause attribution for calls made through this turn runner.
    fn cause(&self) -> CallCause {
        current_call_cause()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn call_cause_scoping_usage_counts_and_prior_lines() {
        let usage = Usage {
            input_tokens: 1_000,
            output_tokens: 250,
            total_tokens: 1_250,
            cached_input_tokens: 600,
            cache_write_tokens: 100,
            reasoning_tokens: 40,
        };
        let cause = CallCause::event("evt-42")
            .with_name("investor_mail")
            .with_task_id("task-7");
        let entry = UsageEntry {
            at_unix_ms: 1_700_000_000_000,
            agent: Some("assistant".into()),
            model: "claude-sonnet".into(),
            elapsed_ms: 320,
            ok: true,
            error: None,
            usage: Some(UsageCounts::from_protocol(&usage)),
            cost_micros: 1_500,
            cause: cause.clone(),
            stop_reason: Some(StopReason::EndTurn),
            refusal: None,
            pictures: 1,
            picture_bytes: 2_048,
            hedge: false,
            retry: true,
            service_tier: Some("priority".into()),
        };
        let val = serde_json::to_value(&entry).unwrap();
        assert_eq!(
            (
                val["cost_micros"].as_u64(),
                val["cause"]["kind"].as_str(),
                val["usage"]["input_tokens_details"]["cached_tokens"].as_u64(),
                val["usage"]["output_tokens_details"]["reasoning_tokens"].as_u64(),
            ),
            (Some(1_500), Some("event"), Some(600), Some(40))
        );
        assert_eq!(serde_json::from_value::<UsageEntry>(val).unwrap(), entry);

        // Legacy lines missing `cause` or setting `cause: null`, plus legacy reflection/shadow kinds.
        let legacy = r#"{"at_unix_ms":1,"agent":"a","model":"gpt-5","elapsed_ms":10,"ok":true,"error":null,"usage":null,"stop_reason":"end_turn","refusal":null}"#;
        let parsed: UsageEntry = serde_json::from_str(legacy).unwrap();
        assert_eq!(
            (parsed.cause, parsed.cost_micros, parsed.service_tier),
            (CallCause::turn(), 0, None)
        );
        let null_cause: UsageEntry =
            serde_json::from_str(&legacy.replace("\"ok\":true,", "\"ok\":true,\"cause\":null,"))
                .unwrap();
        assert_eq!(null_cause.cause, CallCause::turn());
        for old_kind in ["\"reflection\"", "\"shadow\""] {
            let kind: CauseKind = serde_json::from_str(old_kind).unwrap();
            assert_eq!(kind, CauseKind::Look);
        }

        // Thread-local nesting and unwind safety.
        assert_eq!(current_call_cause(), CallCause::turn());
        with_call_cause(CallCause::look().with_name("m").with_id("l1"), || {
            assert_eq!(current_call_cause().kind, CauseKind::Look);
            with_call_cause(CallCause::event("e1"), || {
                assert_eq!(current_call_cause().kind, CauseKind::Event);
            });
            assert_eq!(current_call_cause().kind, CauseKind::Look);
        });
        assert_eq!(current_call_cause(), CallCause::turn());
    }
}
