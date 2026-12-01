//! Coding harness model endpoint (Anthropic Messages + shared codec helpers for `openai_endpoint`).

use serde_json::{Map, Value, json};
use tilo_person_services::model_answers::ModelRefusal;
use tilo_person_services::model_answers::protocol::{
    Content, ErrorKind, Message, ModelRequest, ModelResponse, Role, StopReason, ToolCall,
    ToolChoice, ToolDefinition, ToolResult,
};

use super::EndpointAnswer;
use super::harness::ModelProtocol;
use super::openai_endpoint;

pub const MAX_REQUEST_BYTES: usize = 32 * 1024 * 1024;
pub(super) const DEFAULT_OUTPUT_TOKENS: u32 = 4096;
pub(super) const NOT_PASSED: &str =
    "[something was attached here that this model endpoint does not pass on]";
const EVENTS: &str = "text/event-stream";
pub const PING: &[u8] = b"event: ping\ndata: {\"type\": \"ping\"}\n\n";

#[derive(Clone, Debug, PartialEq)]
pub struct Asked {
    pub request: ModelRequest,
    pub model: String,
    pub stream: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Wanted {
    Message(Box<Asked>),
    Count(u64),
}

pub type Answer = EndpointAnswer;

pub(super) struct ParseSpec {
    pub token_keys: &'static [&'static str],
    pub top_level_system: bool,
    pub parse_turn: fn(&Value, &mut Vec<Message>) -> Result<(), String>,
    pub parse_tool: fn(&Value) -> Option<ToolDefinition>,
    pub parse_choice: fn(Option<&Value>) -> ToolChoice,
    pub fail: fn(u16, &str, &str) -> Answer,
}

const ANTHROPIC_SPEC: ParseSpec = ParseSpec {
    token_keys: &["max_tokens"],
    top_level_system: true,
    parse_turn: said,
    parse_tool: tool,
    parse_choice: tool_choice,
    fail: failure,
};

#[must_use]
pub fn json_reply(status: u16, body: &Value) -> Answer {
    Answer::json(status, body)
}

#[must_use]
pub fn sse_reply(body: Vec<u8>) -> Answer {
    Answer {
        status: 200,
        headers: vec![("content-type".to_owned(), EVENTS.to_owned())],
        body,
    }
}

pub(super) fn sse_event(name: Option<&str>, data: &Value) -> String {
    match name {
        Some(n) => format!("event: {n}\ndata: {data}\n\n"),
        None => format!("data: {data}\n\n"),
    }
}

pub(super) fn sse_data_frames(frames: &[&Value], with_done: bool) -> Vec<u8> {
    let mut out = String::new();
    for frame in frames {
        out.push_str(&sse_event(None, frame));
    }
    if with_done {
        out.push_str("data: [DONE]\n\n");
    }
    out.into_bytes()
}

pub(super) fn route_of(path: &str) -> &str {
    path.split('?')
        .next()
        .unwrap_or_default()
        .trim_end_matches('/')
}

pub(super) fn str_field<'a>(object: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    object.get(key).and_then(Value::as_str)
}

pub(super) fn output_tokens(value: Option<&Value>) -> u32 {
    value
        .and_then(Value::as_u64)
        .map_or(DEFAULT_OUTPUT_TOKENS, |t| {
            u32::try_from(t).unwrap_or(u32::MAX)
        })
}

pub(super) fn text_of(value: &Value, joiner: &str) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Array(blocks) => blocks
            .iter()
            .filter_map(Value::as_object)
            .filter(|b| str_field(b, "type") == Some("text"))
            .filter_map(|b| str_field(b, "text"))
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(joiner),
        _ => String::new(),
    }
}

pub(super) fn image_or_not_passed(parsed: Option<(&str, &str)>) -> Content {
    match parsed {
        Some((media_type, data)) => Content::Image {
            media_type: media_type.to_owned(),
            base64: data.to_owned(),
        },
        None => Content::Text {
            text: NOT_PASSED.to_owned(),
        },
    }
}

pub(super) fn tool_definition(
    object: &Map<String, Value>,
    schema_key: &str,
) -> Option<ToolDefinition> {
    Some(ToolDefinition {
        name: str_field(object, "name")?.to_owned(),
        description: str_field(object, "description")
            .unwrap_or_default()
            .to_owned(),
        input_schema: object
            .get(schema_key)
            .cloned()
            .unwrap_or_else(|| json!({"type": "object"})),
    })
}

pub(super) fn parse_asked(body: &[u8], spec: &ParseSpec) -> Result<Asked, Answer> {
    if body.len() > MAX_REQUEST_BYTES {
        return Err((spec.fail)(
            413,
            "request_too_large",
            "the request is larger than this endpoint reads",
        ));
    }
    let parse = || -> Result<Asked, String> {
        let value: Value =
            serde_json::from_slice(body).map_err(|e| format!("the request is not JSON: {e}"))?;
        let obj = value.as_object().ok_or("the request is not an object")?;
        let mut messages = Vec::new();
        if spec.top_level_system
            && let Some(text) = obj
                .get("system")
                .map(|v| text_of(v, "\n\n"))
                .filter(|t| !t.is_empty())
        {
            messages.push(Message::text(Role::System, text));
        }
        let turns = obj
            .get("messages")
            .and_then(Value::as_array)
            .ok_or("the request has no messages")?;
        for turn in turns {
            (spec.parse_turn)(turn, &mut messages)?;
        }
        let tools: Vec<ToolDefinition> = obj
            .get("tools")
            .and_then(Value::as_array)
            .map_or_else(Vec::new, |ts| {
                ts.iter().filter_map(spec.parse_tool).collect()
            });
        let tool_choice = if tools.is_empty() {
            ToolChoice::Auto
        } else {
            (spec.parse_choice)(obj.get("tool_choice"))
        };
        Ok(Asked {
            request: ModelRequest {
                messages,
                tools,
                tool_choice,
                max_output_tokens: output_tokens(spec.token_keys.iter().find_map(|k| obj.get(*k))),
            },
            model: str_field(obj, "model").unwrap_or_default().to_owned(),
            stream: obj.get("stream").and_then(Value::as_bool).unwrap_or(false),
        })
    };
    parse().map_err(|why| (spec.fail)(400, "invalid_request_error", &why))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModelProtocolCodec {
    AnthropicMessages,
    OpenAiChat,
}

impl ModelProtocolCodec {
    #[must_use]
    pub const fn of(protocol: ModelProtocol) -> Option<Self> {
        match protocol {
            ModelProtocol::AnthropicMessages => Some(Self::AnthropicMessages),
            ModelProtocol::OpenAiChat => Some(Self::OpenAiChat),
            ModelProtocol::None => None,
        }
    }

    /// Parse a wire request into a provider-agnostic [`Asked`], or an immediate HTTP reply.
    ///
    /// # Errors
    /// Returns an [`Answer`] for non-message endpoints (e.g. token counts) or invalid requests.
    pub fn parse(self, method: &str, path: &str, body: &[u8]) -> Result<Asked, Answer> {
        match self {
            Self::AnthropicMessages => match wanted(method, path, body)? {
                Wanted::Message(asked) => Ok(*asked),
                Wanted::Count(tokens) => Err(counted(tokens)),
            },
            Self::OpenAiChat => openai_endpoint::wanted(method, path, body),
        }
    }

    #[must_use]
    pub const fn ping(self) -> &'static [u8] {
        match self {
            Self::AnthropicMessages => PING,
            Self::OpenAiChat => openai_endpoint::PING,
        }
    }

    #[must_use]
    pub const fn stream_begins(self) -> (u16, &'static str) {
        stream_begins()
    }

    #[must_use]
    pub fn payload(self, response: &ModelResponse, model: &str) -> Value {
        let suffix = uuid::Uuid::new_v4().simple();
        match self {
            Self::AnthropicMessages => message(response, model, &format!("msg_{suffix}")),
            Self::OpenAiChat => {
                openai_endpoint::completion(response, model, &format!("chatcmpl_{suffix}"))
            }
        }
    }

    #[must_use]
    pub fn whole(self, response: &ModelResponse, model: &str) -> Answer {
        json_reply(200, &self.payload(response, model))
    }

    #[must_use]
    pub fn events(self, response: &ModelResponse, model: &str) -> Vec<u8> {
        let payload = self.payload(response, model);
        match self {
            Self::AnthropicMessages => events(&payload),
            Self::OpenAiChat => openai_endpoint::events(&payload),
        }
    }

    #[must_use]
    pub fn failed(self, refusal: &ModelRefusal, language: Option<&str>) -> Answer {
        match self {
            Self::AnthropicMessages => {
                let (s, k, w) = refused(refusal, language);
                failure(s, k, &w)
            }
            Self::OpenAiChat => {
                let (s, k, w) = openai_endpoint::refused(refusal, language);
                openai_endpoint::failure(s, k, &w)
            }
        }
    }

    #[must_use]
    pub fn failed_event(self, refusal: &ModelRefusal, language: Option<&str>) -> Vec<u8> {
        match self {
            Self::AnthropicMessages => {
                let (_, k, w) = refused(refusal, language);
                failure_event(k, &w)
            }
            Self::OpenAiChat => {
                let (_, k, w) = openai_endpoint::refused(refusal, language);
                openai_endpoint::failure_event(k, &w)
            }
        }
    }
}

#[must_use]
pub fn failure(status: u16, kind: &str, words: &str) -> Answer {
    json_reply(
        status,
        &json!({"type": "error", "error": {"type": kind, "message": words}}),
    )
}

#[must_use]
pub fn failure_event(kind: &str, words: &str) -> Vec<u8> {
    sse_event(
        Some("error"),
        &json!({"type": "error", "error": {"type": kind, "message": words}}),
    )
    .into_bytes()
}

#[must_use]
pub fn refused(refusal: &ModelRefusal, language: Option<&str>) -> (u16, &'static str, String) {
    let (status, kind) = match refusal {
        ModelRefusal::NoModelLinked { .. } | ModelRefusal::ChoiceUnusable { .. } => {
            (404, "not_found_error")
        }
        ModelRefusal::NoKey { .. } | ModelRefusal::SignedOut { .. } => {
            (401, "authentication_error")
        }
        ModelRefusal::DeviceOffline { .. } => (529, "overloaded_error"),
        ModelRefusal::AddressRefused { .. } | ModelRefusal::WorkspaceRefuses { .. } => {
            (403, "permission_error")
        }
        ModelRefusal::DayLimitReached { .. } => (402, "billing_error"),
        ModelRefusal::CannotTake { .. } => (400, "invalid_request_error"),
        ModelRefusal::KeyRefused { error, .. } => match error.kind {
            ErrorKind::PermissionDenied => (403, "permission_error"),
            ErrorKind::CreditsExhausted => (402, "billing_error"),
            _ => (401, "authentication_error"),
        },
        ModelRefusal::Provider(error) => match error.kind {
            ErrorKind::Authentication => (401, "authentication_error"),
            ErrorKind::PermissionDenied | ErrorKind::Refused => (403, "permission_error"),
            ErrorKind::CreditsExhausted => (402, "billing_error"),
            ErrorKind::NoProvider => (404, "not_found_error"),
            ErrorKind::InvalidRequest | ErrorKind::ContextLimit | ErrorKind::Unsupported => {
                (400, "invalid_request_error")
            }
            ErrorKind::RateLimited => (429, "rate_limit_error"),
            ErrorKind::Unavailable | ErrorKind::Transport | ErrorKind::TimedOut => {
                (529, "overloaded_error")
            }
            _ => (500, "api_error"),
        },
        _ => (500, "api_error"),
    };
    (status, kind, refusal.words(language))
}

/// Parse an Anthropic Messages HTTP request.
///
/// # Errors
/// Returns an Anthropic JSON error [`Answer`] for unsupported routes or invalid bodies.
pub fn wanted(method: &str, path: &str, body: &[u8]) -> Result<Wanted, Answer> {
    match (method, route_of(path)) {
        ("POST", "/v1/messages") => {
            parse_asked(body, &ANTHROPIC_SPEC).map(|asked| Wanted::Message(Box::new(asked)))
        }
        ("POST", "/v1/messages/count_tokens") => Ok(Wanted::Count(
            u64::try_from(body.len() / 4).unwrap_or(u64::MAX),
        )),
        _ => Err(failure(
            404,
            "not_found_error",
            "this endpoint answers model messages and nothing else",
        )),
    }
}

#[must_use]
pub fn counted(tokens: u64) -> Answer {
    json_reply(200, &json!({"input_tokens": tokens}))
}

fn tool_choice(choice: Option<&Value>) -> ToolChoice {
    match choice.and_then(|v| v.get("type")).and_then(Value::as_str) {
        Some("any" | "tool") => ToolChoice::Required,
        Some("none") => ToolChoice::None,
        _ => ToolChoice::Auto,
    }
}

fn picture(block: &Map<String, Value>) -> Content {
    let parsed = block
        .get("source")
        .and_then(Value::as_object)
        .filter(|s| str_field(s, "type") == Some("base64"))
        .and_then(|s| Some((str_field(s, "media_type")?, str_field(s, "data")?)));
    image_or_not_passed(parsed)
}

fn result(block: &Map<String, Value>, pictures: &mut Vec<Content>) -> ToolResult {
    let mut content = String::new();
    match block.get("content") {
        Some(Value::String(text)) => content.push_str(text),
        Some(Value::Array(parts)) => {
            for part in parts.iter().filter_map(Value::as_object) {
                let piece = match str_field(part, "type") {
                    Some("text") => str_field(part, "text").unwrap_or_default(),
                    Some("image") => {
                        pictures.push(picture(part));
                        "[a picture, which follows]"
                    }
                    _ => NOT_PASSED,
                };
                if !content.is_empty() && !piece.is_empty() {
                    content.push('\n');
                }
                content.push_str(piece);
            }
        }
        _ => {}
    }
    ToolResult {
        call_id: str_field(block, "tool_use_id")
            .unwrap_or_default()
            .to_owned(),
        content,
        is_error: block
            .get("is_error")
            .and_then(Value::as_bool)
            .unwrap_or(false),
    }
}

fn said(turn: &Value, messages: &mut Vec<Message>) -> Result<(), String> {
    let role = match turn.get("role").and_then(Value::as_str) {
        Some("user") => Role::User,
        Some("assistant") => Role::Assistant,
        other => {
            return Err(format!(
                "a message's role is user or assistant, not {other:?}"
            ));
        }
    };
    let blocks = match turn.get("content") {
        Some(Value::String(text)) => {
            if !text.is_empty() {
                messages.push(Message::text(role, text.clone()));
            }
            return Ok(());
        }
        Some(Value::Array(blocks)) => blocks,
        _ => return Err("a message's content is text or a list of blocks".into()),
    };
    let (mut results, mut content, mut pictures) = (Vec::new(), Vec::new(), Vec::new());
    for block in blocks.iter().filter_map(Value::as_object) {
        let field = |k: &str| str_field(block, k).unwrap_or_default();
        match (role, field("type")) {
            (_, "text") if !field("text").is_empty() => content.push(Content::Text {
                text: field("text").to_owned(),
            }),
            (_, "text") | (Role::Assistant, "thinking" | "redacted_thinking") => {}
            (Role::User, "image") => content.push(picture(block)),
            (Role::User, "tool_result") => {
                results.push(Content::ToolResult(result(block, &mut pictures)));
            }
            (Role::Assistant, "tool_use") => content.push(Content::ToolCall(ToolCall {
                id: field("id").to_owned(),
                name: field("name").to_owned(),
                input: block.get("input").cloned().unwrap_or_else(|| json!({})),
                extra_content: None,
            })),
            _ => content.push(Content::Text {
                text: NOT_PASSED.to_owned(),
            }),
        }
    }
    if !results.is_empty() {
        messages.push(Message {
            role: Role::Tool,
            content: results,
        });
    }
    content.extend(pictures);
    if !content.is_empty() {
        messages.push(Message { role, content });
    }
    Ok(())
}

fn tool(tool: &Value) -> Option<ToolDefinition> {
    let obj = tool.as_object()?;
    str_field(obj, "type")
        .is_none_or(|k| k == "custom")
        .then(|| tool_definition(obj, "input_schema"))
        .flatten()
}

#[must_use]
pub fn message(response: &ModelResponse, model: &str, id: &str) -> Value {
    let content: Vec<Value> = response
        .message
        .content
        .iter()
        .filter_map(|p| match p {
            Content::Text { text } if !text.is_empty() => {
                Some(json!({"type": "text", "text": text}))
            }
            Content::ToolCall(c) => {
                Some(json!({"type": "tool_use", "id": c.id, "name": c.name, "input": c.input}))
            }
            _ => None,
        })
        .collect();
    let stop_reason = match response.stop_reason {
        StopReason::EndTurn => "end_turn",
        StopReason::ToolCalls => "tool_use",
        StopReason::OutputLimit => "max_tokens",
        StopReason::Refusal => "refusal",
    };
    let u = response.usage;
    let fresh = u
        .input_tokens
        .saturating_sub(u.cached_input_tokens)
        .saturating_sub(u.cache_write_tokens);
    json!({
        "id": id, "type": "message", "role": "assistant", "model": model,
        "content": content, "stop_reason": stop_reason, "stop_sequence": null,
        "usage": {
            "input_tokens": fresh,
            "cache_read_input_tokens": u.cached_input_tokens,
            "cache_creation_input_tokens": u.cache_write_tokens,
            "output_tokens": u.output_tokens,
        },
    })
}

#[must_use]
pub fn whole(message: &Value) -> Answer {
    json_reply(200, message)
}

#[must_use]
pub const fn stream_begins() -> (u16, &'static str) {
    (200, EVENTS)
}

#[must_use]
pub fn events(message: &Value) -> Vec<u8> {
    let mut started = message.clone();
    if let Some(obj) = started.as_object_mut() {
        obj.insert("content".into(), json!([]));
        obj.insert("stop_reason".into(), Value::Null);
        if let Some(u) = obj.get_mut("usage").and_then(Value::as_object_mut) {
            u.insert("output_tokens".into(), json!(0));
        }
    }
    let mut stream = String::new();
    let mut push = |name: &str, data: &Value| stream.push_str(&sse_event(Some(name), data));
    push(
        "message_start",
        &json!({"type": "message_start", "message": started}),
    );
    for (index, block) in message
        .get("content")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let (opened, delta) = if block.get("type").and_then(Value::as_str) == Some("tool_use") {
            let mut opened = block.clone();
            if let Some(o) = opened.as_object_mut() {
                o.insert("input".into(), json!({}));
            }
            let input = block.get("input").cloned().unwrap_or_else(|| json!({}));
            (
                opened,
                json!({"type": "input_json_delta", "partial_json": input.to_string()}),
            )
        } else {
            (
                json!({"type": "text", "text": ""}),
                json!({"type": "text_delta", "text": block.get("text").cloned().unwrap_or_default()}),
            )
        };
        push(
            "content_block_start",
            &json!({"type": "content_block_start", "index": index, "content_block": opened}),
        );
        push(
            "content_block_delta",
            &json!({"type": "content_block_delta", "index": index, "delta": delta}),
        );
        push(
            "content_block_stop",
            &json!({"type": "content_block_stop", "index": index}),
        );
    }
    push(
        "message_delta",
        &json!({
            "type": "message_delta",
            "delta": { "stop_reason": message.get("stop_reason").cloned().unwrap_or_default(), "stop_sequence": null },
            "usage": { "output_tokens": message.pointer("/usage/output_tokens").cloned().unwrap_or_default() },
        }),
    );
    push("message_stop", &json!({"type": "message_stop"}));
    stream.into_bytes()
}

#[cfg(test)]
#[path = "model_endpoint_tests.rs"]
mod tests;
