//! Output chaining between steps of a `tilo_do` `calls: [...]` batch (`$1.field`, `${prev.field}`).

use serde_json::{Map, Value};

#[derive(Clone, Debug, Default)]
pub(super) struct StepOutput {
    /// Only fixed instructions chosen at the source may reach the outer error.
    pub(super) advice: Option<&'static str>,
    /// Correlated terminal success, never taken from output fields or display metadata.
    pub(super) completed: Option<tilo_actions::InvocationId>,
    pub(super) path: Option<String>,
    pub(super) created: Option<String>,
    pub(super) resource: Option<String>,
    pub(super) value: Option<Value>,
}

pub(super) fn expand_step(
    step_index: usize,
    path: &str,
    args: Map<String, Value>,
    outputs: &[StepOutput],
) -> Result<(String, Map<String, Value>), String> {
    let step_num = step_index.saturating_add(1);
    let expanded_path =
        expand_string_as_text(path, outputs).map_err(|w| format!("step {step_num} path: {w}"))?;
    let expanded_args = args
        .into_iter()
        .map(|(k, v)| {
            let v =
                expand_value(v, outputs).map_err(|w| format!("step {step_num} arg `{k}`: {w}"))?;
            Ok((k, v))
        })
        .collect::<Result<Map<_, _>, String>>()?;
    Ok((expanded_path, expanded_args))
}

fn expand_value(value: Value, outputs: &[StepOutput]) -> Result<Value, String> {
    match value {
        Value::String(text) => expand_string_value(&text, outputs),
        Value::Array(items) => items
            .into_iter()
            .map(|i| expand_value(i, outputs))
            .collect::<Result<Vec<_>, _>>()
            .map(Value::Array),
        Value::Object(fields) => fields
            .into_iter()
            .map(|(k, v)| Ok((k, expand_value(v, outputs)?)))
            .collect::<Result<Map<_, _>, _>>()
            .map(Value::Object),
        other => Ok(other),
    }
}

fn expand_string_value(text: &str, outputs: &[StepOutput]) -> Result<Value, String> {
    if !text.contains('$') {
        return Ok(Value::String(text.to_owned()));
    }
    if let Some((parsed, consumed)) = parse_ref_at(text, 0)
        && consumed == text.len()
    {
        return resolve_ref(&parsed, outputs);
    }
    expand_string_as_text(text, outputs).map(Value::String)
}

fn expand_string_as_text(text: &str, outputs: &[StepOutput]) -> Result<String, String> {
    if !text.contains('$') {
        return Ok(text.to_owned());
    }
    let (bytes, mut out, mut i) = (text.as_bytes(), String::with_capacity(text.len()), 0);
    while i < bytes.len() {
        if bytes.get(i) == Some(&b'$')
            && let Some((parsed, end)) = parse_ref_at(text, i)
        {
            match resolve_ref(&parsed, outputs)? {
                Value::String(s) => out.push_str(&s),
                Value::Number(n) => out.push_str(&n.to_string()),
                Value::Bool(b) => out.push_str(if b { "true" } else { "false" }),
                Value::Null => {}
                other => out.push_str(&other.to_string()),
            }
            i = end;
            continue;
        }
        let Some(ch) = text.get(i..).and_then(|s| s.chars().next()) else {
            break;
        };
        out.push(ch);
        i = i.saturating_add(ch.len_utf8());
    }
    Ok(out)
}

struct ParsedRef<'a> {
    raw: &'a str,
    target: StepTarget,
    fields: Vec<&'a str>,
}

enum StepTarget {
    Prev,
    OneBased(usize),
}

fn is_seg_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

fn parse_ref_at(text: &str, start: usize) -> Option<(ParsedRef<'_>, usize)> {
    let after_dollar = text.get(start..)?.strip_prefix('$')?;
    let (braced, body) = match after_dollar.strip_prefix('{') {
        Some(inner) => (true, inner),
        None => (false, after_dollar),
    };
    let (target, after_step) = if let Some(after) = body.strip_prefix("prev.") {
        (StepTarget::Prev, after)
    } else {
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 || body.as_bytes().first() == Some(&b'0') {
            return None;
        }
        (
            StepTarget::OneBased(body.get(..digits)?.parse().ok()?),
            body.get(digits..)?.strip_prefix('.')?,
        )
    };
    let first = *after_step.as_bytes().first()?;
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let (bytes, mut fields, mut pos) = (after_step.as_bytes(), Vec::new(), 0);
    loop {
        let seg_start = pos;
        while bytes.get(pos).copied().is_some_and(is_seg_byte) {
            pos = pos.saturating_add(1);
        }
        if pos == seg_start {
            return None;
        }
        fields.push(after_step.get(seg_start..pos)?);
        if bytes.get(pos) == Some(&b'.')
            && bytes
                .get(pos.saturating_add(1))
                .copied()
                .is_some_and(is_seg_byte)
        {
            pos = pos.saturating_add(1);
        } else {
            break;
        }
    }
    let consumed = body
        .len()
        .saturating_sub(after_step.len())
        .saturating_add(pos);
    let total = if braced {
        if body.as_bytes().get(consumed) != Some(&b'}') {
            return None;
        }
        consumed.saturating_add(3)
    } else {
        consumed.saturating_add(1)
    };
    let end = start.saturating_add(total);
    Some((
        ParsedRef {
            raw: text.get(start..end)?,
            target,
            fields,
        },
        end,
    ))
}

fn resolve_ref(parsed: &ParsedRef<'_>, outputs: &[StepOutput]) -> Result<Value, String> {
    let idx = match parsed.target {
        StepTarget::Prev => outputs.len().checked_sub(1).ok_or_else(|| {
            format!(
                "{} cannot be used on the first step (no earlier step has run)",
                parsed.raw
            )
        })?,
        StepTarget::OneBased(num) => num
            .checked_sub(1)
            .filter(|&i| i < outputs.len())
            .ok_or_else(|| {
                format!(
                    "{} refers to step {num}, but only {} earlier step(s) have run",
                    parsed.raw,
                    outputs.len()
                )
            })?,
    };
    let step = outputs
        .get(idx)
        .ok_or_else(|| format!("{} refers to missing step", parsed.raw))?;
    let err = || missing_field(parsed.raw, idx.saturating_add(1), step);
    if let [field @ ("path" | "created" | "resource")] = parsed.fields.as_slice() {
        if let Some(val) = step.value.as_ref().and_then(|v| v.get(*field)) {
            return Ok(val.clone());
        }
        let fb = match *field {
            "path" => step.created.as_ref().or(step.path.as_ref()),
            "created" => step.created.as_ref(),
            "resource" => step.resource.as_ref(),
            _ => None,
        };
        return fb.cloned().map(Value::String).ok_or_else(err);
    }
    let mut cursor = step.value.as_ref().ok_or_else(err)?;
    for &seg in &parsed.fields {
        cursor = match cursor {
            Value::Object(map) => map.get(seg).ok_or_else(err)?,
            Value::Array(items) => items
                .get(seg.parse::<usize>().map_err(|_| err())?)
                .ok_or_else(err)?,
            _ => return Err(err()),
        };
    }
    Ok(cursor.clone())
}

fn missing_field(raw: &str, step_num: usize, step: &StepOutput) -> String {
    let mut keys: Vec<&str> = Vec::new();
    if step.path.is_some() || step.created.is_some() {
        keys.push("path");
    }
    if step.created.is_some() {
        keys.push("created");
    }
    if step.resource.is_some() {
        keys.push("resource");
    }
    if let Some(map) = step.value.as_ref().and_then(Value::as_object) {
        for k in map.keys() {
            if !keys.contains(&k.as_str()) {
                keys.push(k.as_str());
            }
        }
    }
    if keys.is_empty() {
        format!("{raw} not found (step {step_num} returned no named fields)")
    } else {
        format!("{raw} not found (step {step_num} has: {})", keys.join(", "))
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn expands_refs_leaves_plain_text_and_reports_errors() {
        let outputs = vec![
            StepOutput {
                path: Some("word-processor@record:so.tilo.word_processor:doc-1".into()),
                value: Some(json!({
                    "send": "send-42",
                    "count": 7,
                    "ok": true,
                    "nested": {"id": "n-9"},
                    "items": [{"id": "first"}, {"id": "second"}]
                })),
                ..StepOutput::default()
            },
            StepOutput {
                path: Some("notes/Meeting".into()),
                value: Some(json!({"id": "block-3"})),
                ..StepOutput::default()
            },
            StepOutput {
                path: Some("notes".into()),
                created: Some("notes/note:99".into()),
                resource: Some("note:99".into()),
                ..StepOutput::default()
            },
        ];
        let args = json!({
            "send": "$1.send",
            "count": "$1.count",
            "ok": "${1.ok}",
            "nested_id": "$1.nested.id",
            "second_item": "$1.items.1.id",
            "prev_id": "$prev.id",
            "doc_path": "$1.path",
            "summary": "Saved $1.send in $1.path.",
            "nested_obj": {"ref": "$prev.path", "list": ["$1.count", "x-$1.send"]},
            "price": "Total is $42.00 or $5 and $0.99",
            "env": "$HOME/bin ${HOME} $$ $1 $1."
        })
        .as_object()
        .unwrap()
        .clone();
        let (path, exp) = expand_step(2, "$1.path#append-paragraph", args, &outputs[..2]).unwrap();
        assert_eq!(
            (path.as_str(), exp),
            (
                "word-processor@record:so.tilo.word_processor:doc-1#append-paragraph",
                json!({
                    "send": "send-42",
                    "count": 7,
                    "ok": true,
                    "nested_id": "n-9",
                    "second_item": "second",
                    "prev_id": "block-3",
                    "doc_path": "word-processor@record:so.tilo.word_processor:doc-1",
                    "summary": "Saved send-42 in word-processor@record:so.tilo.word_processor:doc-1.",
                    "nested_obj": {"ref": "notes/Meeting", "list": [7, "x-send-42"]},
                    "price": "Total is $42.00 or $5 and $0.99",
                    "env": "$HOME/bin ${HOME} $$ $1 $1."
                })
                .as_object()
                .unwrap()
                .clone()
            )
        );
        let (c_path, c_exp) = expand_step(
            3,
            "$3.path#append-paragraph",
            json!({"target": "$3.created", "id": "$3.resource"})
                .as_object()
                .unwrap()
                .clone(),
            &outputs,
        )
        .unwrap();
        assert_eq!(
            (c_path.as_str(), &c_exp["target"], &c_exp["id"]),
            (
                "notes/note:99#append-paragraph",
                &json!("notes/note:99"),
                &json!("note:99")
            )
        );
        assert!(
            expand_step(0, "$prev.path#edit", Map::new(), &[])
                .unwrap_err()
                .contains("first step")
                && expand_step(1, "$5.path#edit", Map::new(), &outputs)
                    .unwrap_err()
                    .contains("step 5")
        );
        let err = expand_step(
            2,
            "mail#send",
            json!({"id": "$1.missing"}).as_object().unwrap().clone(),
            &outputs,
        )
        .unwrap_err();
        assert!(
            err.contains("$1.missing not found") && err.contains("path") && err.contains("send"),
            "{err}"
        );
    }
}
