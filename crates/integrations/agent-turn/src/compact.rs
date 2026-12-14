//! Keeping a long turn within its model's context: what tools answered long ago gives way first,
//! compacting down to a lower mark (60% by default) to avoid rewriting every round.
//!
//! The person's request, the model's own words and calls, and the latest round's answers stay
//! whole. Past the turn's high mark, the oldest tool answers are replaced by a line saying they
//! were left out (preserving compact JSON handle summaries when present), and older pictures by a
//! note, until the conversation fits within the low mark. The model can ask the tool again for
//! anything it still needs.

use agent_provider_config::protocol::{Content, Message, Role};

/// What an answer left out reads.
pub(crate) const LEFT_OUT: &str =
    "(an earlier answer, left out to keep within your context: call the tool again if you need it)";

/// Default hysteresis low-water percentage of the context high mark.
pub(crate) const DEFAULT_LOW_MARK_PERCENT: u8 = 60;

/// Default low-water mark for `high`.
#[must_use]
pub(crate) fn default_low_mark(high: usize) -> usize {
    low_mark(high, DEFAULT_LOW_MARK_PERCENT)
}

/// Percentage `percent` (clamped to 100) of `high`.
#[must_use]
pub(crate) fn low_mark(high: usize, percent: u8) -> usize {
    usize::try_from((high as u128).saturating_mul(u128::from(percent.min(100))) / 100)
        .unwrap_or(high)
}

/// The characters `message` carries.
pub(super) fn size(message: &Message) -> usize {
    message
        .content
        .iter()
        .map(|content| match content {
            Content::Text { text } | Content::Reasoning { text, .. } => text.len(),
            Content::Image { base64, .. } => base64.len(),
            Content::ToolCall(call) => call.input.to_string().len(),
            Content::ToolResult(result) => result.content.len(),
        })
        .sum()
}

/// Leave out old tool answers and pictures from `messages` once they exceed `most`, compacting
/// down to [`default_low_mark(most)`].
#[cfg(test)]
pub(crate) fn compact(messages: &mut [Message], most: usize) {
    compact_to(messages, most, default_low_mark(most));
}

fn collect_handles(value: &serde_json::Value, out: &mut Vec<String>, depth: usize) {
    const KEYS: &[&str] = &[
        "agent",
        "conversation",
        "task",
        "path",
        "id",
        "stands",
        "send",
        "issue",
        "event",
    ];
    if depth > 3 || out.len() >= 12 {
        return;
    }
    match value {
        serde_json::Value::Object(map) => {
            for (&key, val) in KEYS.iter().filter_map(|k| map.get(*k).map(|v| (k, v))) {
                let entry = match val {
                    serde_json::Value::String(s) if !s.trim().is_empty() && s.len() <= 80 => {
                        format!("{key}={}", s.trim())
                    }
                    serde_json::Value::Number(n) => format!("{key}={n}"),
                    _ => continue,
                };
                if !out.contains(&entry) {
                    out.push(entry);
                }
            }
            for child in map.values() {
                collect_handles(child, out, depth.saturating_add(1));
            }
        }
        serde_json::Value::Array(array) => {
            for child in array.iter().take(8) {
                collect_handles(child, out, depth.saturating_add(1));
            }
        }
        _ => {}
    }
}

fn compacted_tool_text(content: &str) -> String {
    let mut parts = Vec::new();
    if let Ok(value) = serde_json::from_str::<serde_json::Value>(content.trim()) {
        collect_handles(&value, &mut parts, 0);
    }
    let mut stub = format!("{LEFT_OUT} [kept handles: {}]", parts.join(", "));
    if parts.is_empty() || stub.len() >= content.len() {
        return LEFT_OUT.to_owned();
    }
    let cap = LEFT_OUT.len().saturating_add(260);
    if stub.len() > cap {
        stub.truncate(stub.floor_char_boundary(cap.saturating_sub(1)));
        stub.push(']');
    }
    stub
}

/// Leave out old tool answers and pictures from `messages` once they exceed `high`, compacting
/// down to `low.min(high)`, or until nothing older than the latest tool round is left.
pub(crate) fn compact_to(messages: &mut [Message], high: usize, low: usize) {
    let mut total: usize = messages.iter().map(size).sum();
    if total <= high {
        return;
    }
    // The latest tool answers stay: the model has not read them yet.
    let target = low.min(high);
    let last_tool = messages
        .iter()
        .rposition(|message| matches!(message.role, Role::Tool))
        .unwrap_or(0);
    for message in messages.iter_mut().take(last_tool) {
        if total <= target {
            return;
        }
        let before = size(message);
        for content in &mut message.content {
            match content {
                Content::ToolResult(result) if !result.content.starts_with(LEFT_OUT) => {
                    result.content = compacted_tool_text(&result.content);
                }
                Content::Image { .. } => {
                    *content = Content::Text {
                        text: "(a picture shown earlier)".to_owned(),
                    };
                }
                _ => {}
            }
        }
        total = total.saturating_sub(before.saturating_sub(size(message)));
    }
}

#[cfg(test)]
mod tests {
    use agent_provider_config::protocol::{Content, Message, Role, ToolResult};

    use super::*;

    fn tool_msg(id: &str, body: String) -> Message {
        Message {
            role: Role::Tool,
            content: vec![Content::ToolResult(ToolResult {
                call_id: id.into(),
                content: body,
                is_error: false,
            })],
        }
    }

    fn tool_text(message: &Message) -> &str {
        match &message.content[0] {
            Content::ToolResult(result) => &result.content,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn compaction_marks_hysteresis_and_handle_preservation() {
        assert_eq!(
            (
                DEFAULT_LOW_MARK_PERCENT,
                default_low_mark(400_000),
                low_mark(1_000, 150)
            ),
            (60, 240_000, 1_000)
        );
        let make = || {
            std::iter::once(Message::text(Role::User, "req"))
                .chain((1..=6).map(|i| tool_msg(&i.to_string(), "x".repeat(2_000))))
                .collect::<Vec<_>>()
        };
        let mut msgs = make();
        let snap = msgs.clone();
        compact(&mut msgs, 20_000);
        assert_eq!(msgs, snap);
        compact(&mut msgs, 10_000);
        assert!(
            msgs.iter().map(size).sum::<usize>() <= 6_000
                && msgs[1..=4].iter().all(|m| tool_text(m) == LEFT_OUT)
                && tool_text(&msgs[5]).len() == 2_000
                && tool_text(&msgs[6]).len() == 2_000
        );
        let mut custom = make();
        compact_to(&mut custom, 10_000, 8_500);
        assert_eq!(
            (
                tool_text(&custom[1]),
                tool_text(&custom[2]),
                tool_text(&custom[3]).len()
            ),
            (LEFT_OUT, LEFT_OUT, 2_000)
        );
        let (mut grow, mut rewrites) = (
            vec![
                Message::text(Role::System, "s"),
                Message::text(Role::User, "r"),
            ],
            0usize,
        );
        for r in 0..40 {
            let before = grow.clone();
            grow.push(tool_msg(&r.to_string(), "x".repeat(24_000)));
            compact(&mut grow, 400_000);
            if grow[..before.len()] != before[..] {
                rewrites += 1;
            }
        }
        assert!((2..=5).contains(&rewrites), "rewrites={rewrites}");
        let big = format!(
            r#"{{"agent":"sub-research","conversation":"chat.messages/c1","stands":"working","notes":"{}"}}"#,
            "z".repeat(4_000)
        );
        let mut h = vec![
            Message::text(Role::User, "r"),
            tool_msg("1", big),
            tool_msg("2", "x".repeat(2_000)),
        ];
        compact_to(&mut h, 3_000, 2_500);
        let kept = tool_text(&h[1]);
        assert!(
            kept.starts_with(LEFT_OUT)
                && kept.contains("agent=sub-research")
                && kept.contains("conversation=chat.messages/c1")
                && kept.len() < 400
        );
    }
}
