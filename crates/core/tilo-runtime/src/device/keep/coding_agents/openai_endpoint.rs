//! Machine worker model endpoint in `OpenAI` Chat Completions shape (`/v1/chat/completions`).

use serde_json::{Map, Value, json};
use tilo_person_services::model_answers::ModelRefusal;
use tilo_person_services::model_answers::protocol::{
    Content, Message, ModelResponse, Role, StopReason, ToolCall, ToolChoice, ToolDefinition,
    ToolResult,
};

use super::model_endpoint::{
    self, Answer, Asked, NOT_PASSED, ParseSpec, image_or_not_passed, json_reply, parse_asked,
    route_of, sse_data_frames, str_field, text_of, tool_definition,
};
pub use super::model_endpoint::{stream_begins, whole};

pub const PING: &[u8] = b": ping\n\n";

const OPENAI_SPEC: ParseSpec = ParseSpec {
    token_keys: &["max_completion_tokens", "max_tokens"],
    top_level_system: false,
    parse_turn: said,
    parse_tool: tool,
    parse_choice: tool_choice,
    fail: failure,
};

#[must_use]
pub fn failure(status: u16, kind: &str, words: &str) -> Answer {
    json_reply(status, &json!({"error": {"message": words, "type": kind}}))
}

#[must_use]
pub fn failure_event(kind: &str, words: &str) -> Vec<u8> {
    sse_data_frames(&[&json!({"error": {"message": words, "type": kind}})], true)
}

#[must_use]
pub fn refused(refusal: &ModelRefusal, language: Option<&str>) -> (u16, &'static str, String) {
    let (status, kind, words) = model_endpoint::refused(refusal, language);
    if status == 529 {
        (503, "server_error", words)
    } else {
        (status, kind, words)
    }
}

/// Parse an `OpenAI` Chat Completions HTTP request.
///
/// # Errors
/// Returns an `OpenAI` JSON error [`Answer`] for unsupported routes or invalid bodies.
pub fn wanted(method: &str, path: &str, body: &[u8]) -> Result<Asked, Answer> {
    match (method, route_of(path)) {
        ("POST", "/v1/chat/completions" | "/chat/completions") => parse_asked(body, &OPENAI_SPEC),
        _ => Err(failure(
            404,
            "not_found_error",
            "this endpoint answers chat completions and nothing else",
        )),
    }
}

fn tool_choice(choice: Option<&Value>) -> ToolChoice {
    match choice {
        Some(Value::String(name)) => match name.as_str() {
            "none" => ToolChoice::None,
            "required" => ToolChoice::Required,
            _ => ToolChoice::Auto,
        },
        Some(Value::Object(obj)) if str_field(obj, "type") == Some("function") => {
            ToolChoice::Required
        }
        _ => ToolChoice::Auto,
    }
}

/// Parse inline base64 `data:` image URLs; remote URLs are never fetched.
fn inline_image(part: &Map<String, Value>) -> Content {
    let url = match part.get("image_url") {
        Some(Value::String(u)) => Some(u.as_str()),
        Some(Value::Object(o)) => str_field(o, "url"),
        _ => None,
    };
    let parsed = url.and_then(|u| {
        let (meta, data) = u.strip_prefix("data:")?.split_once(',')?;
        let mt = meta.strip_suffix(";base64")?.trim();
        (!mt.is_empty() && !data.is_empty()).then_some((mt, data))
    });
    image_or_not_passed(parsed)
}

fn said(turn: &Value, messages: &mut Vec<Message>) -> Result<(), String> {
    let obj = turn.as_object().ok_or("a message is not an object")?;
    match str_field(obj, "role") {
        Some("system" | "developer") => {
            if let Some(t) = obj
                .get("content")
                .map(|v| text_of(v, "\n\n"))
                .filter(|t| !t.is_empty())
            {
                messages.push(Message::text(Role::System, t));
            }
            Ok(())
        }
        Some("user") => user_message(obj, messages),
        Some("assistant") => assistant_message(obj, messages),
        Some("tool") => {
            let res = Content::ToolResult(ToolResult {
                call_id: str_field(obj, "tool_call_id")
                    .unwrap_or_default()
                    .to_owned(),
                content: obj
                    .get("content")
                    .map_or_else(String::new, |v| text_of(v, "\n")),
                is_error: false,
            });
            if let Some(last) = messages.last_mut()
                && last.role == Role::Tool
            {
                last.content.push(res);
            } else {
                messages.push(Message {
                    role: Role::Tool,
                    content: vec![res],
                });
            }
            Ok(())
        }
        other => Err(format!(
            "a message's role is system, developer, user, assistant or tool, not {other:?}"
        )),
    }
}

fn user_message(obj: &Map<String, Value>, messages: &mut Vec<Message>) -> Result<(), String> {
    match obj.get("content") {
        Some(Value::String(text)) => {
            if !text.is_empty() {
                messages.push(Message::text(Role::User, text.clone()));
            }
            Ok(())
        }
        Some(Value::Array(parts)) => {
            let mut content = Vec::new();
            for p in parts.iter().filter_map(Value::as_object) {
                match str_field(p, "type") {
                    Some("text") => {
                        if let Some(t) = str_field(p, "text").filter(|t| !t.is_empty()) {
                            content.push(Content::Text { text: t.to_owned() });
                        }
                    }
                    Some("image_url") => content.push(inline_image(p)),
                    _ => content.push(Content::Text {
                        text: NOT_PASSED.to_owned(),
                    }),
                }
            }
            if !content.is_empty() {
                messages.push(Message {
                    role: Role::User,
                    content,
                });
            }
            Ok(())
        }
        _ => Err("a user message's content is text or a list of parts".into()),
    }
}

fn assistant_message(obj: &Map<String, Value>, messages: &mut Vec<Message>) -> Result<(), String> {
    let mut content = Vec::new();
    if let Some(text) = obj
        .get("content")
        .filter(|v| !v.is_null())
        .map(|v| text_of(v, "\n"))
        .filter(|t| !t.is_empty())
    {
        content.push(Content::Text { text });
    }
    for call in obj
        .get("tool_calls")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_object)
    {
        let func = call
            .get("function")
            .and_then(Value::as_object)
            .ok_or("a tool call has no function")?;
        let input = match func.get("arguments") {
            None | Some(Value::Null) => json!({}),
            Some(Value::String(raw)) if raw.trim().is_empty() => json!({}),
            Some(Value::String(raw)) => serde_json::from_str::<Value>(raw)
                .map_err(|e| format!("a tool call's arguments are not JSON: {e}"))?,
            Some(other) => other.clone(),
        };
        content.push(Content::ToolCall(ToolCall {
            id: str_field(call, "id").unwrap_or_default().to_owned(),
            name: str_field(func, "name").unwrap_or_default().to_owned(),
            input,
            extra_content: None,
        }));
    }
    if !content.is_empty() {
        messages.push(Message {
            role: Role::Assistant,
            content,
        });
    }
    Ok(())
}

fn tool(tool: &Value) -> Option<ToolDefinition> {
    let obj = tool.as_object()?;
    (str_field(obj, "type") == Some("function"))
        .then(|| tool_definition(obj.get("function")?.as_object()?, "parameters"))
        .flatten()
}

#[must_use]
pub fn completion(response: &ModelResponse, model: &str, id: &str) -> Value {
    let (mut text, mut tool_calls) = (String::new(), Vec::new());
    for part in &response.message.content {
        match part {
            Content::Text { text: piece } if !piece.is_empty() => text.push_str(piece),
            Content::ToolCall(c) => tool_calls.push(json!({
                "id": c.id, "type": "function",
                "function": {"name": c.name, "arguments": c.input.to_string()},
            })),
            _ => {}
        }
    }
    let mut message = Map::new();
    message.insert("role".into(), json!("assistant"));
    message.insert(
        "content".into(),
        if text.is_empty() && !tool_calls.is_empty() {
            Value::Null
        } else {
            json!(text)
        },
    );
    if !tool_calls.is_empty() {
        message.insert("tool_calls".into(), Value::Array(tool_calls));
    }
    let finish_reason = match response.stop_reason {
        StopReason::EndTurn => "stop",
        StopReason::ToolCalls => "tool_calls",
        StopReason::OutputLimit => "length",
        StopReason::Refusal => "content_filter",
    };
    let u = response.usage;
    let total = u
        .total_tokens
        .max(u.input_tokens.saturating_add(u.output_tokens));
    json!({
        "id": id, "object": "chat.completion", "created": 0, "model": model,
        "choices": [{"index": 0, "message": Value::Object(message), "finish_reason": finish_reason}],
        "usage": {
            "prompt_tokens": u.input_tokens, "completion_tokens": u.output_tokens, "total_tokens": total,
            "prompt_tokens_details": {"cached_tokens": u.cached_input_tokens},
        },
    })
}

#[must_use]
pub fn events(completion: &Value) -> Vec<u8> {
    let (empty, zero, stop) = (json!(""), json!(0), json!("stop"));
    let id = completion.get("id").unwrap_or(&empty);
    let model = completion.get("model").unwrap_or(&empty);
    let created = completion.get("created").unwrap_or(&zero);
    let choice = completion.pointer("/choices/0");
    let msg = choice.and_then(|c| c.get("message"));
    let finish = choice.and_then(|c| c.get("finish_reason")).unwrap_or(&stop);
    let mut delta = Map::new();
    delta.insert("role".into(), json!("assistant"));
    if let Some(c) = msg.and_then(|m| m.get("content")).filter(|c| !c.is_null()) {
        delta.insert("content".into(), c.clone());
    }
    if let Some(calls) = msg
        .and_then(|m| m.get("tool_calls"))
        .and_then(Value::as_array)
        .filter(|c| !c.is_empty())
    {
        let indexed: Vec<Value> = calls
            .iter()
            .enumerate()
            .map(|(i, call)| {
                let mut e = call.as_object().cloned().unwrap_or_default();
                e.insert("index".into(), json!(i));
                Value::Object(e)
            })
            .collect();
        delta.insert("tool_calls".into(), Value::Array(indexed));
    }
    let chunk = |d: Value, fin: &Value, usage: Option<&Value>| {
        let mut body = json!({
            "id": id, "object": "chat.completion.chunk", "created": created, "model": model,
            "choices": [{"index": 0, "delta": d, "finish_reason": fin}],
        });
        if let (Some(u), Some(o)) = (usage, body.as_object_mut()) {
            o.insert("usage".into(), u.clone());
        }
        body
    };
    let first = chunk(Value::Object(delta), &Value::Null, None);
    let done = chunk(
        json!({}),
        finish,
        Some(completion.get("usage").unwrap_or(&Value::Null)),
    );
    sse_data_frames(&[&first, &done], true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::device::keep::coding_agents::model_endpoint::DEFAULT_OUTPUT_TOKENS;
    use tilo_person_services::model_answers::protocol::{ErrorKind, ModelError};

    #[test]
    #[allow(
        clippy::too_many_lines,
        reason = "consolidated OpenAI translation and error mapping test"
    )]
    fn openai_translation_blocks_remote_images_and_maps_errors() {
        let parsed = wanted(
            "POST",
            "/v1/chat/completions?api-version=2025",
            json!({
                "model": "gpt-5-mini", "max_completion_tokens": 16000, "stream": true,
                "tools": [
                    {"type": "function", "function": {"name": "run_cmd", "description": "Run", "parameters": {"type": "object"}}},
                    {"type": "code_interpreter"}
                ],
                "tool_choice": {"type": "function", "function": {"name": "run_cmd"}},
                "messages": [
                    {"role": "developer", "content": "Be concise."},
                    {"role": "user", "content": [
                        {"type": "text", "text": "Inspect."},
                        {"type": "image_url", "image_url": {"url": "data:image/png;base64,aGk="}},
                        {"type": "image_url", "image_url": {"url": "https://example.com/secret.png"}},
                    ]},
                    {"role": "assistant", "content": "Checking.", "tool_calls": [{"id": "call_1", "type": "function", "function": {"name": "run_cmd", "arguments": "{\"cmd\":\"ls\"}"}}]},
                    {"role": "tool", "tool_call_id": "call_1", "content": "README.md"},
                ]
            })
            .to_string()
            .as_bytes(),
        )
        .unwrap();
        assert_eq!(
            (
                parsed.model.as_str(),
                parsed.stream,
                parsed.request.max_output_tokens,
                parsed.request.tool_choice
            ),
            ("gpt-5-mini", true, 16000, ToolChoice::Required)
        );
        assert_eq!(
            parsed
                .request
                .tools
                .iter()
                .map(|t| t.name.as_str())
                .collect::<Vec<_>>(),
            ["run_cmd"]
        );
        assert_eq!(
            parsed.request.messages,
            [
                Message::text(Role::System, "Be concise."),
                Message {
                    role: Role::User,
                    content: vec![
                        Content::Text {
                            text: "Inspect.".into()
                        },
                        Content::Image {
                            media_type: "image/png".into(),
                            base64: "aGk=".into()
                        },
                        Content::Text {
                            text: NOT_PASSED.into()
                        },
                    ]
                },
                Message {
                    role: Role::Assistant,
                    content: vec![
                        Content::Text {
                            text: "Checking.".into()
                        },
                        Content::ToolCall(ToolCall {
                            id: "call_1".into(),
                            name: "run_cmd".into(),
                            input: json!({"cmd": "ls"}),
                            extra_content: None
                        }),
                    ]
                },
                Message {
                    role: Role::Tool,
                    content: vec![Content::ToolResult(ToolResult {
                        call_id: "call_1".into(),
                        content: "README.md".into(),
                        is_error: false
                    })]
                },
            ]
        );

        let plain = wanted(
            "POST",
            "/chat/completions",
            br#"{"model":"m","messages":[{"role":"user","content":"hi"}]}"#,
        )
        .unwrap();
        assert_eq!(
            (plain.request.max_output_tokens, plain.request.tool_choice),
            (DEFAULT_OUTPUT_TOKENS, ToolChoice::Auto)
        );
        assert_eq!(wanted("GET", "/v1/models", b"").unwrap_err().status, 404);
        assert_eq!(
            wanted("POST", "/v1/chat/completions", b"not json")
                .unwrap_err()
                .status,
            400
        );
        let (st, kind, _) = refused(
            &ModelRefusal::Provider(ModelError::new(ErrorKind::TimedOut)),
            None,
        );
        assert_eq!(
            (st, kind, PING),
            (503, "server_error", b": ping\n\n".as_slice())
        );
        let (st_offline, kind_offline, _) = refused(
            &ModelRefusal::DeviceOffline {
                device: "Studio".into(),
            },
            None,
        );
        assert_eq!((st_offline, kind_offline), (503, "server_error"));
        let failure_bytes = failure_event("billing_error", "limit");
        let chunks: Vec<&str> = std::str::from_utf8(&failure_bytes)
            .unwrap()
            .split("\n\n")
            .filter(|s| !s.is_empty())
            .collect();
        assert_eq!((chunks.len(), chunks[1]), (2, "data: [DONE]"));
    }
}
