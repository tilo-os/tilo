//! Project a single authorized workspace invocation into the value read by `invoked`.

use crate::runtime::Invoked;
use serde_json::Value;
use tilo_action_services::workspace_invocations;
pub use tilo_action_services::workspace_invocations::Invocation;
use tilo_actions::InvocationId;

/// The invocation the text `read` names: its id, alone or as the last step of the address it
/// is kept at (`<workspace>/<id>`, `tilo.invocations:<id>`, `…#answer:<id>`).
#[must_use]
pub fn invocation_in(read: &str) -> Option<InvocationId> {
    read.rsplit(['/', ':', '#'])
        .find_map(|part| match part.trim().parse::<InvocationId>() {
            Ok(id) => Some(id),
            Err(why) => {
                tracing::trace!(%why, part, "a word of a read names no invocation");
                None
            }
        })
}

/// `item`, the record of the invocation `id`, as a view reads it.
#[must_use]
pub fn invoked(workspace: &str, id: &str, item: &Invocation) -> Invoked {
    let state = serde_json::to_value(item.status)
        .ok()
        .and_then(|status| status.as_str().map(str::to_owned))
        .unwrap_or_default();
    let duration_ms = item
        .ended_ms
        .map_or(0, |ended| ended.saturating_sub(item.started_ms).max(0));
    let input_tokens = item
        .spend
        .as_ref()
        .map(|s| i64::try_from(s.input_tokens).unwrap_or(i64::MAX))
        .or_else(|| {
            item.output
                .as_ref()
                .and_then(|o| o.get("input_tokens"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    let output_tokens = item
        .spend
        .as_ref()
        .map(|s| i64::try_from(s.output_tokens).unwrap_or(i64::MAX))
        .or_else(|| {
            item.output
                .as_ref()
                .and_then(|o| o.get("output_tokens"))
                .and_then(Value::as_i64)
        })
        .unwrap_or(0);
    let tokens = item
        .output
        .as_ref()
        .and_then(|o| o.get("tokens"))
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
        .unwrap_or_else(|| input_tokens.saturating_add(output_tokens));
    Invoked {
        workspace: workspace.to_owned(),
        id: id.to_owned(),
        state,
        action: item.action.clone().unwrap_or_default(),
        title: item.title.clone().unwrap_or_default(),
        summary: item.summary.clone().unwrap_or_default(),
        failure: item.failure.clone().unwrap_or_default(),
        // The invocations it made, its steps: its own calls of the same id are not steps of it.
        calls: item
            .calls
            .iter()
            .filter(|call| call.as_str() != id)
            .cloned()
            .collect(),
        provider: answered(item, "provider", |spend| spend.provider.as_deref()),
        model: answered(item, "model", |spend| spend.model.as_deref()),
        cost: cost_of(item),
        made: item.made.clone(),
        duration_ms,
        output: format_output(item.output.as_ref()),
        changes: item.changes,
        undone: item.undone,
        undoable: item.undoable,
        tokens,
        input_tokens,
        output_tokens,
        started_ms: item.started_ms,
    }
}

/// Compact readable text of an invocation's output value, bounded so a large payload never floods
/// the conversation view.
fn format_output(output: Option<&Value>) -> String {
    const MAX_OUTPUT_CHARS: usize = 1200;
    let Some(value) = output else {
        return String::new();
    };
    let text = match value {
        Value::Null => return String::new(),
        Value::String(s) => s.trim().to_owned(),
        Value::Object(map) => {
            // Skip pure turn-metadata objects (`provider`/`model`/`cost_usd`/`tokens`/`taken`/`summary`).
            let visible: serde_json::Map<String, Value> = map
                .iter()
                .filter(|(k, _)| {
                    !matches!(
                        k.as_str(),
                        "provider" | "model" | "cost_usd" | "tokens" | "taken" | "summary"
                    )
                })
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            if visible.is_empty() {
                return String::new();
            }
            serde_json::to_string_pretty(&Value::Object(visible)).unwrap_or_default()
        }
        other => serde_json::to_string_pretty(other).unwrap_or_default(),
    };
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= MAX_OUTPUT_CHARS {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// What answered the model calls of `item` under `key` (`provider`, `model`): what an agent's
/// turn answered with keeps them (`provider`, `model`), and a model call keeps its spend.
fn answered(
    item: &Invocation,
    key: &str,
    spent: impl Fn(&workspace_invocations::Spend) -> Option<&str>,
) -> String {
    item.output
        .as_ref()
        .and_then(|output| output.get(key))
        .and_then(Value::as_str)
        .or_else(|| item.spend.as_ref().and_then(spent))
        .unwrap_or_default()
        .to_owned()
}

/// What the model calls of `item` cost, in US dollars: a turn's whole cost as it answered it
/// (`cost_usd`), else the spend its one model call kept.
fn cost_of(item: &Invocation) -> f64 {
    #[allow(
        clippy::cast_precision_loss,
        reason = "a cost in dollars is shown, never counted again"
    )]
    let spent = || {
        item.spend
            .as_ref()
            .map(|spend| spend.cost_micros as f64 / 1_000_000.0)
    };
    item.output
        .as_ref()
        .and_then(|output| output.get("cost_usd"))
        .and_then(Value::as_f64)
        .or_else(spent)
        .unwrap_or_default()
}
