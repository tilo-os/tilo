//! Runtime drift and loop detector for hosted agent turns and coding workers.

use std::collections::VecDeque;

use tilo_agent_turn::Answer;
use tilo_model_gateway::host_backend::protocol::ToolCall;

/// Consecutive identical failing tool calls before triggering a drift stop.
pub const MAX_REPEATED_FAILURES: usize = 3;
/// Consecutive identical tool calls (even succeeding) before triggering a loop warning/stop.
pub const MAX_IDENTICAL_CALLS: usize = 5;
/// Consecutive failing tool steps of any kind before stopping a stalled turn.
pub const MAX_CONSECUTIVE_ERRORS: usize = 6;

/// Why a turn or sub-agent was flagged as drifting or looping.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DriftSignal {
    RepeatedFailure {
        tool: String,
        target: String,
        count: usize,
    },
    IdenticalLoop {
        tool: String,
        target: String,
        count: usize,
    },
    SustainedErrors {
        count: usize,
    },
}

impl DriftSignal {
    #[must_use]
    pub fn summary(&self) -> String {
        match self {
            Self::RepeatedFailure {
                tool,
                target,
                count,
            } => format!(
                "Stopped after {count} identical failing calls to `{tool}` ({target}). Try a different approach or check permissions."
            ),
            Self::IdenticalLoop {
                tool,
                target,
                count,
            } => format!(
                "Stopped after repeating `{tool}` ({target}) {count} times without progress."
            ),
            Self::SustainedErrors { count } => {
                format!("Stopped after {count} consecutive tool errors without making progress.")
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecordedCall {
    tool: String,
    target: String,
    fingerprint: String,
    is_error: bool,
}

/// Stateful per-turn drift watcher tracking recent tool calls and failures.
#[derive(Clone, Debug, Default)]
pub struct DriftWatch {
    recent: VecDeque<RecordedCall>,
    consecutive_errors: usize,
    tripped: Option<DriftSignal>,
}

impl DriftWatch {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Observe one completed tool call and return a [`DriftSignal`] if a loop/stall threshold trips.
    pub fn observe(&mut self, call: &ToolCall, answer: &Answer) -> Option<DriftSignal> {
        if let Some(existing) = &self.tripped {
            return Some(existing.clone());
        }
        let target = call
            .input
            .get("path")
            .or_else(|| call.input.get("url"))
            .or_else(|| call.input.get("query"))
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let fingerprint = format!(
            "{}:{}",
            call.name,
            blake3::hash(call.input.to_string().as_bytes()).to_hex()
        );
        if answer.is_error {
            self.consecutive_errors = self.consecutive_errors.saturating_add(1);
        } else {
            self.consecutive_errors = 0;
        }
        let rec = RecordedCall {
            tool: call.name.clone(),
            target: target.clone(),
            fingerprint: fingerprint.clone(),
            is_error: answer.is_error,
        };
        if self.recent.len() >= 16 {
            self.recent.pop_front();
        }
        self.recent.push_back(rec);

        let trailing_same = self
            .recent
            .iter()
            .rev()
            .take_while(|r| r.fingerprint == fingerprint)
            .count();
        let trailing_same_err = self
            .recent
            .iter()
            .rev()
            .take_while(|r| r.fingerprint == fingerprint && r.is_error)
            .count();

        let signal = if trailing_same_err >= MAX_REPEATED_FAILURES {
            Some(DriftSignal::RepeatedFailure {
                tool: call.name.clone(),
                target,
                count: trailing_same_err,
            })
        } else if trailing_same >= MAX_IDENTICAL_CALLS {
            Some(DriftSignal::IdenticalLoop {
                tool: call.name.clone(),
                target,
                count: trailing_same,
            })
        } else if self.consecutive_errors >= MAX_CONSECUTIVE_ERRORS {
            Some(DriftSignal::SustainedErrors {
                count: self.consecutive_errors,
            })
        } else {
            None
        };
        if let Some(sig) = &signal {
            self.tripped = Some(sig.clone());
        }
        signal
    }

    #[must_use]
    pub fn tripped(&self) -> Option<&DriftSignal> {
        self.tripped.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(name: &str, path: &str) -> ToolCall {
        ToolCall {
            id: "1".into(),
            name: name.into(),
            input: json!({"path": path}),
            extra_content: None,
        }
    }

    #[test]
    fn drift_watch_catches_repeated_failures_and_identical_loops() {
        let mut w = DriftWatch::new();
        let err = Answer::failed("not found");
        let ok = Answer {
            text: "ok".into(),
            pictures: Vec::new(),
            is_error: false,
        };
        assert!(
            w.observe(&call("tilo_read", "notes/missing"), &err)
                .is_none()
        );
        assert!(
            w.observe(&call("tilo_read", "notes/missing"), &err)
                .is_none()
        );
        assert!(matches!(
            w.observe(&call("tilo_read", "notes/missing"), &err),
            Some(DriftSignal::RepeatedFailure { count: 3, .. })
        ));

        let mut w2 = DriftWatch::new();
        for i in 0..4 {
            assert!(w2.observe(&call("tilo_ls", "notes"), &ok).is_none(), "{i}");
        }
        assert!(matches!(
            w2.observe(&call("tilo_ls", "notes"), &ok),
            Some(DriftSignal::IdenticalLoop { count: 5, .. })
        ));
    }
}
