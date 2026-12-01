//! Coalesced streaming writer and multi-round reply buffer with reasoning cap and silent-turn support.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tilo_agent_turn::Hearing;
use tilo_lock::MutexRecover as _;
use tilo_model_gateway::host_backend::protocol::StreamEvent;

/// Maximum characters kept for live streaming reasoning text before capping.
pub const MAX_REASONING_CHARS: usize = 4_000;
/// Coalescing interval between streaming edits posted to the conversation.
pub const STREAM_PACE: Duration = Duration::from_millis(120);

/// Accumulated text and reasoning across streaming deltas and multiple tool rounds.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Written {
    /// Text committed from earlier rounds of this turn.
    earlier: String,
    /// Text streamed during the current model round.
    round: String,
    /// Bounded reasoning preview streamed during the current model round.
    reasoning: String,
    /// Whether this turn is permitted to finish silently without posting any reply.
    allow_silent: bool,
    /// Whether any visible reply has already been flushed to the conversation.
    flushed: bool,
}

impl Written {
    #[must_use]
    pub fn new(allow_silent: bool) -> Self {
        Self {
            allow_silent,
            ..Self::default()
        }
    }

    /// Absorb one streaming event from the model.
    pub fn absorb(&mut self, event: &StreamEvent) {
        match event {
            StreamEvent::TextDelta { text } => self.round.push_str(text),
            StreamEvent::ReasoningDelta { text } => {
                let current = self.reasoning.chars().count();
                if current < MAX_REASONING_CHARS {
                    let room = MAX_REASONING_CHARS.saturating_sub(current);
                    self.reasoning.extend(text.chars().take(room));
                }
            }
            StreamEvent::Failed { .. } => self.reset_round(),
            _ => {}
        }
    }

    /// Commit the completed round's visible text (if any) and reset per-round buffers.
    pub fn finish_round(&mut self) {
        let piece = self.round.trim();
        if !piece.is_empty() {
            if !self.earlier.is_empty() {
                self.earlier.push_str("\n\n");
            }
            self.earlier.push_str(piece);
        }
        self.round.clear();
        self.reasoning.clear();
    }

    /// Reset only the current round's uncommitted buffer (e.g. on a model retry).
    pub fn reset_round(&mut self) {
        self.round.clear();
        self.reasoning.clear();
    }

    /// Combined visible text across earlier rounds and the active round.
    #[must_use]
    pub fn text(&self) -> String {
        let round = self.round.trim();
        match (self.earlier.is_empty(), round.is_empty()) {
            (true, true) => String::new(),
            (false, true) => self.earlier.clone(),
            (true, false) => round.to_owned(),
            (false, false) => format!("{}\n\n{round}", self.earlier),
        }
    }

    /// Bounded reasoning preview for the active round.
    #[must_use]
    pub fn reasoning(&self) -> &str {
        &self.reasoning
    }

    /// Whether any non-whitespace visible words have been produced so far.
    #[must_use]
    pub fn has_visible_words(&self) -> bool {
        !self.earlier.trim().is_empty() || !self.round.trim().is_empty()
    }

    /// Whether the final answer lacks visible words and is NOT an allowed silent turn.
    #[must_use]
    pub fn lacks(&self) -> bool {
        !self.allow_silent && !self.has_visible_words()
    }

    /// Whether a silent finish should suppress writing an empty message.
    #[must_use]
    pub fn is_silent_finish(&self, final_words: &str) -> bool {
        self.allow_silent && final_words.trim().is_empty() && !self.flushed
    }

    pub fn mark_flushed(&mut self) {
        self.flushed = true;
    }
}

/// Coalesced stream consumer wrapping `Written` and invoking a sink at most every [`STREAM_PACE`].
pub struct Writes {
    state: Arc<Mutex<Written>>,
    pace: Duration,
}

impl Writes {
    #[must_use]
    pub fn new(allow_silent: bool) -> Self {
        Self {
            state: Arc::new(Mutex::new(Written::new(allow_silent))),
            pace: STREAM_PACE,
        }
    }

    #[must_use]
    pub fn state(&self) -> Arc<Mutex<Written>> {
        Arc::clone(&self.state)
    }

    /// Drain `hearing`, updating `Written` and calling `on_flush(visible_text)` at coalesced intervals.
    pub async fn follow<F, Fut>(&self, mut hearing: Hearing, mut on_flush: F)
    where
        F: FnMut(String) -> Fut + Send,
        Fut: std::future::Future<Output = ()> + Send,
    {
        let mut last_flush = tilo_clock::now()
            .checked_sub(self.pace)
            .unwrap_or_else(tilo_clock::now);
        let mut last_sent = String::new();
        while let Some(events) = hearing.next().await {
            let should_flush = tilo_clock::now().saturating_duration_since(last_flush) >= self.pace;
            let current = {
                let mut guard = self.state.lock_recover();
                for event in &events {
                    guard.absorb(event);
                }
                if should_flush {
                    Some(guard.text())
                } else {
                    None
                }
            };
            let maybe_text = current.filter(|current| !current.is_empty() && current != &last_sent);
            if let Some(text) = maybe_text {
                on_flush(text.clone()).await;
                last_sent = text;
                last_flush = tilo_clock::now();
                self.state.lock_recover().mark_flushed();
            }
        }
        let current = {
            let mut guard = self.state.lock_recover();
            guard.finish_round();
            guard.text()
        };
        let final_round = (!current.is_empty() && current != last_sent).then_some(current);
        if let Some(text) = final_round {
            on_flush(text).await;
            self.state.lock_recover().mark_flushed();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn written_joins_rounds_caps_reasoning_and_handles_silent_turns() {
        let mut w = Written::new(false);
        assert!(w.lacks() && !w.has_visible_words());
        w.absorb(&StreamEvent::ReasoningDelta {
            text: "r".repeat(MAX_REASONING_CHARS + 500),
        });
        assert_eq!(w.reasoning().chars().count(), MAX_REASONING_CHARS);
        assert!(w.lacks());

        w.absorb(&StreamEvent::TextDelta {
            text: "First paragraph.".into(),
        });
        assert!(w.has_visible_words() && !w.lacks());
        w.finish_round();
        w.absorb(&StreamEvent::TextDelta {
            text: "Second paragraph.".into(),
        });
        assert_eq!(w.text(), "First paragraph.\n\nSecond paragraph.");

        let silent = Written::new(true);
        assert!(!silent.lacks());
        assert!(silent.is_silent_finish("   "));
        assert!(!silent.is_silent_finish("Something to say."));
    }
}
