//! A thought a provider writes into the content of the message it belongs
//! to.
//!
//! Google's OpenAI-compatible endpoint returns a thought summary, where one
//! is asked for, inside the assistant message's own `content`, and its
//! documentation names no form for it. These forms are read here, alone or
//! together: a delta or message its provider marks with
//! `extra_content.google.thought`, a content part marked `thought`, and, at
//! Google's endpoint only, text between `<thought>` and `</thought>` at the
//! head of a content. Each is the message's thought and never its answer.

use serde_json::Value;

/// The tag that opens a thought at the head of a content.
const OPEN: &str = "<thought>";
/// The tag that closes it.
const CLOSE: &str = "</thought>";

/// Whether its provider marks `delta`, or a whole message, as a thought.
pub(super) fn marked(delta: &Value) -> bool {
    delta.pointer("/extra_content/google/thought") == Some(&Value::Bool(true))
}

/// Whether its provider marks the content part `part` as a thought, as
/// Google's own interface marks one.
pub(super) fn part(part: &Value) -> bool {
    part.get("thought") == Some(&Value::Bool(true))
}

/// Drops any sequence of leading `</thought>` tags, along with whitespace between
/// or immediately after dropped tags. Text that begins with no closing tag is
/// returned untouched, preserving any leading whitespace.
pub(super) fn strip_closing(text: &str) -> &str {
    let mut rest = text;
    let mut dropped = false;
    while let Some(after) = rest.trim_start().strip_prefix(CLOSE) {
        rest = after;
        dropped = true;
    }
    if dropped { rest.trim_start() } else { rest }
}

/// A whole content split at the thought at its head: the thought, and the
/// answer after it. A content that begins with no thought is all answer; any
/// sequence of closing tags at its head, left by a thought that came marked, is
/// dropped.
pub(super) fn split(content: &str) -> (Option<&str>, &str) {
    let seen = content.trim_start();
    if let Some(inside) = seen.strip_prefix(OPEN) {
        return match inside.find(CLOSE) {
            Some(end) => {
                let after = inside
                    .get(end.saturating_add(CLOSE.len())..)
                    .unwrap_or_default();
                (inside.get(..end), strip_closing(after))
            }
            None => (Some(inside), ""),
        };
    }
    (None, strip_closing(content))
}

/// Where a content stands against the thought at its head.
#[derive(Default, PartialEq, Eq)]
enum At {
    /// At Google's endpoint before any thought or answer: what came may still
    /// become `<thought>` or `</thought>`.
    Head,
    /// Inside the thought.
    Thought,
    /// Expecting any sequence of leading `</thought>` closing tags (after a marked
    /// thought or after a closing tag).
    Closing {
        /// Whether at least one closing tag has already been dropped in this
        /// sequence, in which case whitespace after it is dropped too.
        dropped: bool,
    },
    /// Past the thought, or in a content that began with none.
    #[default]
    Answer,
}

/// Reads the thought at the head of one message's content apart from the
/// answer after it, in whatever pieces the content arrives.
#[derive(Default)]
pub(super) struct Thoughts {
    at: At,
    /// What came and may still be part of a tag.
    held: String,
}

impl Thoughts {
    /// A reader for one message's content; `google` enables reading tagged
    /// `<thought>...</thought>` and leading `</thought>` from the start.
    pub(super) const fn new(google: bool) -> Self {
        Self {
            at: if google { At::Head } else { At::Answer },
            held: String::new(),
        }
    }

    /// Whether unmarked text still needs to pass through this reader.
    pub(super) fn active(&self) -> bool {
        self.at != At::Answer
    }

    /// Note that a provider-marked thought arrived. Unless already inside a
    /// tagged `<thought>`, begin watching the following unmarked text for any
    /// stray leading `</thought>` closing tags; returns any non-tag text that
    /// was still buffered before the marked thought.
    pub(super) fn marked(&mut self) -> Option<String> {
        if self.at == At::Thought {
            return None;
        }
        let flushed = match self.at {
            At::Closing { dropped: true } if self.held.trim().is_empty() => {
                self.held.clear();
                None
            }
            _ => {
                let held = std::mem::take(&mut self.held);
                (!held.is_empty()).then_some(held)
            }
        };
        self.at = At::Closing { dropped: false };
        flushed
    }

    /// Take the content's next `text`. What is known now comes back in
    /// order: each piece, and whether it is the thought's.
    pub(super) fn take(&mut self, text: &str) -> Vec<(bool, String)> {
        let mut known = Vec::new();
        self.held.push_str(text);
        loop {
            match self.at {
                At::Head => {
                    let seen = self.held.trim_start();
                    if let Some(inside) = seen.strip_prefix(OPEN) {
                        self.held = inside.to_owned();
                        self.at = At::Thought;
                    } else if let Some(after) = seen.strip_prefix(CLOSE) {
                        self.held = after.to_owned();
                        self.at = At::Closing { dropped: true };
                    } else if OPEN.starts_with(seen) || CLOSE.starts_with(seen) {
                        break;
                    } else {
                        self.at = At::Answer;
                    }
                }
                At::Thought => {
                    if let Some(end) = self.held.find(CLOSE) {
                        let after = self.held.split_off(end.saturating_add(CLOSE.len()));
                        self.held.truncate(end);
                        known.push((true, std::mem::replace(&mut self.held, after)));
                        self.at = At::Closing { dropped: false };
                    } else {
                        // The longest tail that may be the closing tag's
                        // beginning stays held.
                        let tail = (1..CLOSE.len())
                            .rev()
                            .find(|&length| {
                                CLOSE
                                    .get(..length)
                                    .is_some_and(|begun| self.held.ends_with(begun))
                            })
                            .unwrap_or(0);
                        let tail = self.held.split_off(self.held.len().saturating_sub(tail));
                        known.push((true, std::mem::replace(&mut self.held, tail)));
                        break;
                    }
                }
                At::Closing { dropped } => {
                    let seen = self.held.trim_start();
                    if let Some(after) = seen.strip_prefix(CLOSE) {
                        self.held = after.to_owned();
                        self.at = At::Closing { dropped: true };
                    } else if CLOSE.starts_with(seen) {
                        if dropped {
                            self.held = seen.to_owned();
                        }
                        break;
                    } else {
                        if dropped {
                            self.held = seen.to_owned();
                        }
                        self.at = At::Answer;
                    }
                }
                At::Answer => {
                    known.push((false, std::mem::take(&mut self.held)));
                    break;
                }
            }
        }
        known.retain(|(_, piece)| !piece.is_empty());
        known
    }

    /// The content ended: what was still held, and whether it is the
    /// thought's.
    pub(super) fn end(&mut self) -> Option<(bool, String)> {
        let held = std::mem::take(&mut self.held);
        (!held.is_empty()).then(|| (self.at == At::Thought, held))
    }
}
