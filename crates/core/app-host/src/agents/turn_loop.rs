//! Turn-loop configuration, silent-turn policy, drift guardrails, and per-cause model usage helpers.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;
use tilo_agent_session::model::{CallCause, CauseKind};
use tilo_agent_turn::Answer;
use tilo_lock::MutexRecover as _;
use tilo_model_gateway::host_backend::protocol::ToolCall;

use super::offered::{self, RoundFinish};
use super::supervision::drift::{DriftSignal, DriftWatch};

/// Default per-round timeout for normal hosted agent turns.
pub const TURN_TIME: Duration = Duration::from_secs(180);
/// Maximum output tokens per turn round.
pub const ANSWER_TOKENS: u32 = 16_384;
/// Maximum tool result bytes shown back to the model per call.
pub const MOST_RESULT_BYTES: usize = 48 * 1024;
/// Maximum drift alerts before the loop terminates a looping turn.
pub const MAX_DRIFT_ALERTS: u32 = 2;

/// Whether a turn caused by `cause` is allowed to finish silently with no visible reply.
#[must_use]
pub const fn allow_silent_for(cause: &CallCause) -> bool {
    matches!(cause.kind, CauseKind::Look | CauseKind::Event)
}

/// Configuration for executing one agent turn loop.
#[derive(Clone, Debug)]
pub struct TurnLoopConfig {
    pub is_intro: bool,
    pub call_cause: CallCause,
    pub output_tokens: u32,
    pub result_bytes: usize,
    pub round_time: Duration,
    pub most_rounds: Option<usize>,
}

impl TurnLoopConfig {
    #[must_use]
    pub fn standard(call_cause: CallCause) -> Self {
        Self {
            is_intro: false,
            call_cause,
            output_tokens: ANSWER_TOKENS,
            result_bytes: MOST_RESULT_BYTES,
            round_time: TURN_TIME,
            most_rounds: None,
        }
    }

    #[must_use]
    pub fn intro(call_cause: CallCause) -> Self {
        Self {
            is_intro: true,
            call_cause,
            output_tokens: ANSWER_TOKENS,
            result_bytes: MOST_RESULT_BYTES,
            round_time: TURN_TIME,
            most_rounds: Some(2),
        }
    }

    #[must_use]
    pub const fn allow_silent(&self) -> bool {
        !self.is_intro && allow_silent_for(&self.call_cause)
    }
}

/// Per-turn runtime state shared by `tilo_agent_turn::Doing` callbacks:
/// parallel read classifier, 1-round finish hints, and drift-loop detection.
pub struct TurnLoopState {
    reads: Mutex<HashSet<String>>,
    finish: Arc<Mutex<RoundFinish>>,
    drift: Mutex<DriftWatch>,
    drift_alerts: Mutex<u32>,
    drift_stopped: AtomicBool,
}

impl TurnLoopState {
    #[must_use]
    pub fn new(reads: HashSet<String>) -> Self {
        Self {
            reads: Mutex::new(reads),
            finish: Arc::new(Mutex::new(RoundFinish::default())),
            drift: Mutex::new(DriftWatch::new()),
            drift_alerts: Mutex::new(0),
            drift_stopped: AtomicBool::new(false),
        }
    }

    #[must_use]
    pub fn round_finish_handle(&self) -> Arc<Mutex<RoundFinish>> {
        Arc::clone(&self.finish)
    }

    pub fn set_reads(&self, reads: HashSet<String>) {
        *self.reads.lock_recover() = reads;
    }

    pub fn on_round_calls_start(&self) {
        self.finish.lock_recover().reset();
    }

    #[must_use]
    pub fn can_run_in_parallel(&self, call: &ToolCall) -> bool {
        self.reads.lock_recover().contains(&call.name)
            || (call.name == "tilo_do"
                && call.input.get("calls").is_none()
                && call.input.get("reply_if_ok").is_none()
                && call.input.get("reply_if_asked").is_none()
                && call
                    .input
                    .get("path")
                    .and_then(Value::as_str)
                    .is_some_and(offered::is_read_only_action_path))
            || offered::can_run_in_parallel(call)
    }

    pub fn note_hint(&self, reply_if_ok: Option<String>, reply_if_asked: Option<String>) {
        self.finish
            .lock_recover()
            .note_hint(reply_if_ok, reply_if_asked);
    }

    pub fn note_tool_outcome(&self, call: &ToolCall, answer: &Answer) -> Option<(DriftSignal, u32)> {
        self.finish.lock_recover().note_outcome(answer);
        let signal = self.drift.lock_recover().observe(call, answer)?;
        let mut count = self.drift_alerts.lock_recover();
        *count = count.saturating_add(1);
        let n = *count;
        drop(count);
        if n >= MAX_DRIFT_ALERTS
            && matches!(
                signal,
                DriftSignal::IdenticalLoop { .. } | DriftSignal::RepeatedFailure { .. }
            )
        {
            self.drift_stopped.store(true, Ordering::Relaxed);
        }
        Some((signal, n))
    }

    #[must_use]
    pub fn drift_stopped(&self) -> bool {
        self.drift_stopped.load(Ordering::Relaxed)
    }

    #[must_use]
    pub fn take_finished_by_tools(&self, has_visible_words: bool) -> Option<String> {
        if has_visible_words {
            return None;
        }
        self.finish.lock_recover().take_reply()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(name: &str, input: Value) -> ToolCall {
        ToolCall {
            id: "c1".into(),
            name: name.into(),
            input,
            extra_content: None,
        }
    }

    #[test]
    fn silent_policy_parallel_checks_and_drift_termination() {
        assert!(allow_silent_for(&CallCause::look()));
        assert!(allow_silent_for(&CallCause::event("ev-1")));
        assert!(!allow_silent_for(&CallCause::turn()));
        assert!(!TurnLoopConfig::intro(CallCause::look()).allow_silent());

        let state = TurnLoopState::new(HashSet::from(["custom_read".to_owned()]));
        assert!(state.can_run_in_parallel(&call("custom_read", json!({}))));
        assert!(state.can_run_in_parallel(&call(
            "tilo_do",
            json!({"path": "mail/inbox#list-messages"})
        )));
        assert!(!state.can_run_in_parallel(&call(
            "tilo_do",
            json!({"path": "mail/inbox#send"})
        )));

        state.on_round_calls_start();
        state.note_hint(Some("Done in 1 round.".into()), None);
        let ok = Answer {
            text: "ok".into(),
            pictures: Vec::new(),
            is_error: false,
        };
        let _ = state.note_tool_outcome(&call("tilo_do", json!({"path": "notes#create"})), &ok);
        assert_eq!(state.take_finished_by_tools(true), None);
        assert_eq!(
            state.take_finished_by_tools(false).as_deref(),
            Some("Done in 1 round.")
        );

        let err = Answer::failed("not found");
        let loop_call = call("tilo_read", json!({"path": "notes/missing"}));
        assert!(!state.drift_stopped());
        for _ in 0..4 {
            let _ = state.note_tool_outcome(&loop_call, &err);
        }
        assert!(state.drift_stopped());
    }
}
