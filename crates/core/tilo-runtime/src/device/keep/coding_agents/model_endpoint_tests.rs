use serde_json::{Value, json};
use tilo_person_services::model_answers::Interaction;
use tilo_person_services::model_answers::protocol::{ModelError, Usage};

use super::*;

fn asked(body: &Value) -> Asked {
    match wanted(
        "POST",
        "/v1/messages?beta=true",
        body.to_string().as_bytes(),
    ) {
        Ok(Wanted::Message(a)) => *a,
        other => panic!("expected message, got {other:?}"),
    }
}

fn answered(content: Vec<Content>, stop_reason: StopReason, usage: Usage) -> ModelResponse {
    ModelResponse {
        message: Message {
            role: Role::Assistant,
            content,
        },
        stop_reason,
        usage,
        cost_micros: 0,
    }
}

fn stream(bytes: &[u8]) -> Vec<(String, Value)> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .split("\n\n")
        .filter(|e| !e.is_empty())
        .map(|e| {
            let (name, data) = e.split_once('\n').unwrap();
            (
                name.strip_prefix("event: ").unwrap().to_owned(),
                serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap(),
            )
        })
        .collect()
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "consolidated Anthropic request translation and token counting test"
)]
fn anthropic_request_translation_defaults_errors_and_count() {
    let a = asked(&json!({
        "model": "claude-opus-5", "max_tokens": 32000, "stream": true,
        "system": [{"type": "text", "text": "You are a coding agent."}, {"type": "text", "text": "Work in /work/app."}],
        "tools": [
            {"name": "Bash", "description": "Run a command", "input_schema": {"type": "object", "properties": {"command": {"type": "string"}}}},
            {"type": "web_search_20250305", "name": "web_search"},
            {"type": "custom", "name": "Read"},
        ],
        "tool_choice": {"type": "any"},
        "messages": [
            {"role": "user", "content": "Why did daily use fall?"},
            {"role": "assistant", "content": [
                {"type": "thinking", "thinking": "first the deploys", "signature": "sig"},
                {"type": "text", "text": "Looking at the deploys."},
                {"type": "tool_use", "id": "toolu_1", "name": "Bash", "input": {"command": "git log"}},
            ]},
            {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "toolu_1", "content": [
                    {"type": "text", "text": "three commits"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "aGk="}},
                ]},
                {"type": "text", "text": "Also check Tuesday."},
            ]},
        ],
    }));
    assert_eq!(
        (
            a.model.as_str(),
            a.stream,
            a.request.max_output_tokens,
            a.request.tool_choice
        ),
        ("claude-opus-5", true, 32000, ToolChoice::Required)
    );
    assert_eq!(
        a.request
            .tools
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>(),
        ["Bash", "Read"]
    );
    assert_eq!(
        a.request.messages,
        [
            Message::text(
                Role::System,
                "You are a coding agent.\n\nWork in /work/app."
            ),
            Message::text(Role::User, "Why did daily use fall?"),
            Message {
                role: Role::Assistant,
                content: vec![
                    Content::Text {
                        text: "Looking at the deploys.".into()
                    },
                    Content::ToolCall(ToolCall {
                        id: "toolu_1".into(),
                        name: "Bash".into(),
                        input: json!({"command": "git log"}),
                        extra_content: None
                    }),
                ]
            },
            Message {
                role: Role::Tool,
                content: vec![Content::ToolResult(ToolResult {
                    call_id: "toolu_1".into(),
                    content: "three commits\n[a picture, which follows]".into(),
                    is_error: false
                })]
            },
            Message {
                role: Role::User,
                content: vec![
                    Content::Text {
                        text: "Also check Tuesday.".into()
                    },
                    Content::Image {
                        media_type: "image/png".into(),
                        base64: "aGk=".into()
                    },
                ]
            },
        ]
    );

    let plain = asked(&json!({
        "model": "m",
        "messages": [{"role": "user", "content": "hi"}],
        "tool_choice": {"type": "any"}
    }));
    assert!(
        !plain.stream
            && plain.request.max_output_tokens == DEFAULT_OUTPUT_TOKENS
            && plain.request.tool_choice == ToolChoice::Auto
    );

    for (m, p, b, st, kind) in [
        (
            "POST",
            "/v1/messages",
            &b"not json"[..],
            400,
            "invalid_request_error",
        ),
        (
            "POST",
            "/v1/messages",
            &b"{\"model\":\"m\"}"[..],
            400,
            "invalid_request_error",
        ),
        (
            "POST",
            "/v1/messages",
            &b"{\"messages\":[{\"role\":\"system\",\"content\":\"x\"}]}"[..],
            400,
            "invalid_request_error",
        ),
        ("GET", "/v1/models", &b""[..], 404, "not_found_error"),
        ("POST", "/v1/complete", &b"{}"[..], 404, "not_found_error"),
    ] {
        let err = wanted(m, p, b).unwrap_err();
        let v: Value = serde_json::from_slice(&err.body).unwrap();
        assert_eq!(
            (err.status, v["type"].as_str(), v["error"]["type"].as_str()),
            (st, Some("error"), Some(kind)),
            "{m} {p}"
        );
    }
    assert_eq!(
        wanted("POST", "/v1/messages/count_tokens", &vec![b'x'; 4000]).unwrap(),
        Wanted::Count(1000)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&counted(1000).body).unwrap(),
        json!({"input_tokens": 1000})
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "consolidated Anthropic response streaming and refusal mapping test"
)]
fn anthropic_response_streaming_and_refusals() {
    let resp = answered(
        vec![
            Content::Reasoning {
                text: "kept on the host".into(),
                extra_content: None,
            },
            Content::Text {
                text: "It is Safari.".into(),
            },
            Content::ToolCall(ToolCall {
                id: "call-1".into(),
                name: "Bash".into(),
                input: json!({"command": "git diff"}),
                extra_content: None,
            }),
        ],
        StopReason::ToolCalls,
        Usage {
            input_tokens: 1200,
            output_tokens: 80,
            total_tokens: 1280,
            cached_input_tokens: 1000,
            cache_write_tokens: 150,
            reasoning_tokens: 0,
        },
    );
    let said = message(&resp, "claude-opus-5", "msg_1");
    assert_eq!(
        said["usage"],
        json!({
            "input_tokens": 50,
            "cache_read_input_tokens": 1000,
            "cache_creation_input_tokens": 150,
            "output_tokens": 80
        })
    );
    assert_eq!(said["stop_reason"], "tool_use");
    let w = whole(&said);
    assert_eq!(
        (w.status, w.content_type()),
        (200, Some("application/json"))
    );

    let evs = stream(&events(&said));
    assert_eq!(
        evs.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        [
            "message_start",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "content_block_start",
            "content_block_delta",
            "content_block_stop",
            "message_delta",
            "message_stop"
        ]
    );
    assert_eq!(
        evs[2].1["delta"],
        json!({"type": "text_delta", "text": "It is Safari."})
    );
    assert_eq!(
        serde_json::from_str::<Value>(evs[5].1["delta"]["partial_json"].as_str().unwrap()).unwrap(),
        json!({"command": "git diff"})
    );
    assert_eq!(
        message(
            &answered(
                vec![Content::Text {
                    text: "Done.".into()
                }],
                StopReason::EndTurn,
                Usage::default()
            ),
            "m",
            "m3"
        )["stop_reason"],
        "end_turn"
    );
    assert_eq!(
        message(
            &answered(Vec::new(), StopReason::OutputLimit, Usage::default()),
            "m",
            "m4"
        )["stop_reason"],
        "max_tokens"
    );

    let day = ModelRefusal::DayLimitReached {
        agent: "Coder".into(),
        limit_micros: 5_000_000,
        spent_micros: 5_100_000,
    };
    let (st, k, words) = refused(&day, None);
    assert!(st == 402 && k == "billing_error" && words.contains("Coder") && words.contains("$5"));
    for (r, es, ek) in [
        (
            ModelRefusal::NoModelLinked {
                kind: Interaction::Subtask,
            },
            404,
            "not_found_error",
        ),
        (
            ModelRefusal::NoKey {
                provider: "Anthropic".into(),
            },
            401,
            "authentication_error",
        ),
        (
            ModelRefusal::SignedOut {
                provider: "OpenAI".into(),
            },
            401,
            "authentication_error",
        ),
        (
            ModelRefusal::DeviceOffline {
                device: "Studio".into(),
            },
            529,
            "overloaded_error",
        ),
        (
            ModelRefusal::Provider(ModelError::new(ErrorKind::RateLimited)),
            429,
            "rate_limit_error",
        ),
        (
            ModelRefusal::Provider(ModelError::new(ErrorKind::TimedOut)),
            529,
            "overloaded_error",
        ),
        (
            ModelRefusal::Provider(ModelError::new(ErrorKind::ContextLimit)),
            400,
            "invalid_request_error",
        ),
        (
            ModelRefusal::Provider(ModelError::new(ErrorKind::CreditsExhausted)),
            402,
            "billing_error",
        ),
        (
            ModelRefusal::KeyRefused {
                provider: "Anthropic".into(),
                error: ModelError::new(ErrorKind::Authentication),
            },
            401,
            "authentication_error",
        ),
        (
            ModelRefusal::KeyRefused {
                provider: "Anthropic".into(),
                error: ModelError::new(ErrorKind::CreditsExhausted),
            },
            402,
            "billing_error",
        ),
    ] {
        let (s, kind, w) = refused(&r, None);
        assert_eq!((s, kind, w.is_empty()), (es, ek, false), "{r:?}");
    }
    assert_eq!(
        stream(&failure_event("billing_error", &words))[0].0,
        "error"
    );
    assert_eq!(
        (stream(PING)[0].0.as_str(), stream_begins()),
        ("ping", (200, "text/event-stream"))
    );
}

/// Shared wire round-trip test for both Anthropic and `OpenAI` codecs (whole JSON + SSE streaming).
#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
#[allow(
    clippy::too_many_lines,
    reason = "shared wire round-trip test for Anthropic and OpenAI codecs"
)]
async fn anthropic_and_openai_wire_round_trips_whole_and_streamed() {
    use std::sync::{Arc, Mutex};
    use test_http::{Reply, Responder};
    use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

    async fn post(url: &str, path: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
        let host_port = url.strip_prefix("http://").unwrap();
        let mut sock = tokio::net::TcpStream::connect(host_port).await.unwrap();
        let head = format!(
            "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        sock.write_all(head.as_bytes()).await.unwrap();
        sock.write_all(body).await.unwrap();
        let mut raw = Vec::new();
        tilo_test_env::within("model endpoint HTTP reply", sock.read_to_end(&mut raw))
            .await
            .unwrap();
        let split = raw.windows(4).position(|b| b == b"\r\n\r\n").unwrap();
        let hdr = std::str::from_utf8(&raw[..split]).unwrap().to_owned();
        let status: u16 = hdr.split_whitespace().nth(1).unwrap().parse().unwrap();
        (status, hdr, raw[split + 4..].to_vec())
    }

    let expected = answered(
        vec![
            Content::Text {
                text: "Checking now.".into(),
            },
            Content::ToolCall(ToolCall {
                id: "call_2".into(),
                name: "lookup".into(),
                input: json!({"count": 3}),
                extra_content: None,
            }),
        ],
        StopReason::ToolCalls,
        Usage {
            input_tokens: 1200,
            output_tokens: 80,
            total_tokens: 1280,
            cached_input_tokens: 1000,
            cache_write_tokens: 150,
            reasoning_tokens: 0,
        },
    );

    for (codec, path, payload_fn) in [
        (
            ModelProtocolCodec::AnthropicMessages,
            "/v1/messages",
            (|stream: bool| {
                json!({
                    "model": "claude-test-roundtrip",
                    "max_tokens": 512,
                    "stream": stream,
                    "system": "Be brief.",
                    "messages": [{"role": "user", "content": "Inspect this."}]
                })
            }) as fn(bool) -> Value,
        ),
        (
            ModelProtocolCodec::OpenAiChat,
            "/v1/chat/completions",
            (|stream: bool| {
                json!({
                    "model": "openai-test-roundtrip",
                    "max_completion_tokens": 512,
                    "stream": stream,
                    "messages": [
                        {"role": "system", "content": "Be brief."},
                        {"role": "user", "content": "Inspect this."}
                    ]
                })
            }) as fn(bool) -> Value,
        ),
    ] {
        let seen = Arc::new(Mutex::new(None::<Asked>));
        let (seen_s, reply_body) = (Arc::clone(&seen), expected.clone());
        let server = Responder::serve(move |peer| {
            let req = peer.request();
            let parsed = codec.parse(&req.method, &req.target, &req.body).unwrap();
            let (is_stream, m) = (parsed.stream, parsed.model.clone());
            *seen_s.lock().unwrap() = Some(parsed);
            if is_stream {
                let ev = codec.events(&reply_body, &m);
                let _ = peer.begin_sse() && peer.write(&ev);
            } else {
                let r = codec.whole(&reply_body, &m);
                peer.reply(
                    &Reply::status(r.status)
                        .header("Content-Type", r.content_type().unwrap())
                        .body(r.body),
                );
            }
        });

        let whole_req = payload_fn(false).to_string();
        let (st, hdr, body) = post(&server.url(), path, whole_req.as_bytes()).await;
        assert_eq!(st, 200, "{hdr}");
        let parsed_whole = seen.lock().unwrap().take().unwrap();
        assert!(!parsed_whole.stream && parsed_whole.request.max_output_tokens == 512);
        let decoded: Value = serde_json::from_slice(&body).unwrap();
        assert!(decoded.to_string().contains("Checking now."));

        let sse_req = payload_fn(true).to_string();
        let (st_sse, hdr_sse, body_sse) = post(&server.url(), path, sse_req.as_bytes()).await;
        assert_eq!(st_sse, 200, "{hdr_sse}");
        assert!(hdr_sse.to_ascii_lowercase().contains("text/event-stream"));
        let parsed_sse = seen.lock().unwrap().take().unwrap();
        assert!(parsed_sse.stream);
        let sse_text = String::from_utf8(body_sse).unwrap();
        assert!(sse_text.contains("Checking now."));
    }
}
