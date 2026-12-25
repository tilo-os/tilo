//! Tool-free reviews use the selected API and settle its final usage once.
use super::*;
use agent_provider_config::{OpenAiApi, TokenLimitParam, wire};
use neutral::{Content, ErrorKind, StopReason};
use serde_json::{Value, json};
use test_http::{Reply, Responder};

const APIS: [OpenAiApi; 2] = [OpenAiApi::Responses, OpenAiApi::ChatCompletions];

fn request() -> neutral::ModelRequest {
    neutral::Conversation::new("Return one JSON object", "Draft a fictional plan")
        .request(Vec::new(), 128_000)
}

fn review<'a>(profile: &'a ProviderProfile, request: &'a neutral::ModelRequest) -> PersonTurn<'a> {
    PersonTurn {
        profile,
        request,
        model: "gpt-6.2-sol",
        key: None,
        json_object: true,
        timeout: tilo_test_env::hang_bound(),
        private_addresses: true,
        quiet: None,
    }
}

fn local(server: &Responder, api: OpenAiApi) -> ProviderProfile {
    let mut profile = ProviderProfile::hosted(ProviderProtocol::OpenAiCompatible);
    profile.endpoint = format!("{}/v1", server.url());
    profile.openai_api = Some(api);
    profile.token_limit_param = Some(TokenLimitParam::MaxCompletionTokens);
    profile
}

fn answer(api: OpenAiApi, words: &str) -> Value {
    match api {
        OpenAiApi::Responses => json!({
            "status":"completed",
            "output":[
                {"type":"reasoning","summary":[{"type":"summary_text","text":"separate"}]},
                {"type":"message","role":"assistant","content":[{"type":"output_text","text":words}]}
            ],
            "usage":{"input_tokens":200,"input_tokens_details":{"cached_tokens":100},
                "output_tokens":5200,"output_tokens_details":{"reasoning_tokens":100},
                "total_tokens":5400}
        }),
        OpenAiApi::ChatCompletions => json!({
            "choices":[{"index":0,"finish_reason":"stop",
                "message":{"role":"assistant","content":words}}],
            "usage":{"prompt_tokens":200,"prompt_tokens_details":{"cached_tokens":100},
                "completion_tokens":5200,"completion_tokens_details":{"reasoning_tokens":100},
                "total_tokens":5400}
        }),
    }
}

fn metered(response: &neutral::ModelResponse) {
    assert_eq!(response.usage.input_tokens, 200);
    assert_eq!(response.usage.output_tokens, 5200);
    assert_eq!(response.usage.cached_input_tokens, 100);
    assert_eq!(response.usage.reasoning_tokens, 100);
    assert_eq!(response.usage.total_tokens, 5400);
    assert_eq!(response.cost_micros, 52_210);
}

type TurnResult = Result<neutral::ModelResponse, neutral::ModelError>;

// Make the transport choice for the official profile, then send only to
// loopback, preserving the selected route and its token-limit field.
async fn whole(fixture: ProviderProfile, model: &str) -> TurnResult {
    let mut official = ProviderProfile::hosted(ProviderProtocol::OpenAiCompatible);
    if fixture.openai_api == Some(OpenAiApi::ChatCompletions) {
        official.openai_api = fixture.openai_api;
    }
    let request = request();
    let mut turn = review(&official, &request);
    turn.model = model;
    let stream = !whole_review(&turn);
    turn.profile = &fixture;
    PersonProviders::new()
        .unwrap()
        .deliver(
            turn,
            &mut |_| panic!("unexpected preview"),
            provider_call::Delivery::Protected,
            stream,
        )
        .await
}

async fn respond(api: OpenAiApi, status: u16, body: String) -> TurnResult {
    respond_once(api, "gpt-6.2-sol", Reply::status(status).body(body)).await
}

async fn respond_once(api: OpenAiApi, model: &str, reply: Reply) -> TurnResult {
    let server = Responder::start(vec![
        reply.header("Content-Type", "application/json"),
        Reply::status(500),
    ]);
    let result = whole(local(&server, api), model).await;
    let requests = server.drain_requests();
    assert_eq!(requests.len(), 1);
    let sent: Value = serde_json::from_slice(&requests[0].body).unwrap();
    assert_eq!(sent["model"], model);
    for key in ["stream", "stream_options", "prompt_cache_key"] {
        assert!(sent.get(key).is_none());
    }
    match api {
        OpenAiApi::Responses => {
            assert_eq!(requests[0].target, "/v1/responses");
            assert_eq!(sent["store"], false);
            assert_eq!(sent["max_output_tokens"], 128_000);
        }
        OpenAiApi::ChatCompletions => {
            assert_eq!(requests[0].target, "/v1/chat/completions");
            assert_eq!(sent["response_format"]["type"], "json_object");
            assert_eq!(sent["max_completion_tokens"], 128_000);
        }
    }
    result
}

#[tokio::test]
async fn a_large_plan_fits_whole_even_when_its_stream_exceeds_the_wire_budget() {
    let words = json!({"lifeSummary":" entry".repeat(5000),"correctionsCount":2}).to_string();
    for api in APIS {
        // With per-token envelopes the wire fills before the final usage
        // arrives. The same words fit comfortably in a single answer.
        let delta = match api {
            OpenAiApi::Responses => json!({
                "type":"response.output_text.delta","item_id":format!("msg_{}", "a".repeat(48)),
                "output_index":1,"content_index":0,"sequence_number":1,
                "delta":" entry","logprobs":[],"obfuscation":"abcdefghijklmnop"
            }),
            OpenAiApi::ChatCompletions => json!({
                "id":format!("chatcmpl-{}", "x".repeat(29)),
                "object":"chat.completion.chunk","created":1_700_000_000,"model":"gpt-6.2-sol",
                "service_tier":"default","system_fingerprint":null,
                "choices":[{"index":0,"delta":{"content":" entry"},"logprobs":null,"finish_reason":null}]
            }),
        };
        let sse = format!("data: {delta}\n\n").repeat(5000);
        assert!(sse.len() > wire::MOST_BYTES);
        let mut reader = wire::Stream::new(match api {
            OpenAiApi::Responses => wire::Api::Responses,
            OpenAiApi::ChatCompletions => wire::Api::Chat,
        });
        assert_eq!(
            reader.push(sse.as_bytes(), &mut Vec::new()),
            Err(wire::StreamError::TooLarge)
        );
        let result = respond(api, 200, answer(api, &words).to_string())
            .await
            .unwrap();
        metered(&result);
        assert_eq!(result.stop_reason, StopReason::EndTurn);
        assert_eq!(
            result.message.content.last(),
            Some(&Content::Text {
                text: words.clone()
            })
        );
        if api == OpenAiApi::Responses {
            assert!(
                matches!(result.message.content.first(), Some(Content::Reasoning { text, .. }) if text == "separate")
            );
        }
    }
}

fn token_fields(api: OpenAiApi) -> (&'static str, &'static str) {
    match api {
        OpenAiApi::Responses => ("input_tokens", "output_tokens"),
        OpenAiApi::ChatCompletions => ("prompt_tokens", "completion_tokens"),
    }
}

fn full_answer(api: OpenAiApi, words: &str) -> Value {
    let mut value = answer(api, words);
    let (input, output) = token_fields(api);
    let usage = &mut value["usage"];
    usage[input] = json!(922_000);
    usage[format!("{input}_details")]["cached_tokens"] = json!(100_000);
    usage[output] = json!(128_000);
    usage[format!("{output}_details")]["reasoning_tokens"] = json!(8_000);
    usage["total_tokens"] = json!(1_050_000);
    value
}

#[tokio::test]
async fn a_full_review_survives_json_escaping_and_settles_its_actual_usage() {
    let escaped =
        json!({"summary":" información".repeat(75_000),"notes":"“one”\n“two”"}).to_string();
    let long = json!({"summary":" information".repeat(110_000)}).to_string();
    assert!(escaped.len() < MAX_STREAM_BYTES && long.len() > MAX_STREAM_BYTES);
    for api in APIS {
        for words in [&escaped, &long] {
            let mut value = full_answer(api, words);
            if api == OpenAiApi::Responses && words == &long {
                value["output"][0]["id"] = json!("rs_1");
                value["output"][0]["encrypted_content"] = json!("a".repeat(512 * 1024));
            }
            let body = value.to_string().replace('ó', r"\u00f3");
            assert!(body.len() > MAX_STREAM_BYTES);
            let result = respond(api, 200, body).await.unwrap();
            assert!(
                matches!(result.message.content.last(), Some(Content::Text {text}) if text == words)
            );
            assert_eq!(result.stop_reason, StopReason::EndTurn);
            assert_eq!(result.usage.input_tokens, 922_000);
            assert_eq!(result.usage.cached_input_tokens, 100_000);
            assert_eq!(result.usage.output_tokens, 128_000);
            assert_eq!(result.usage.reasoning_tokens, 8_000);
            assert_eq!(result.usage.total_tokens, 1_050_000);
            assert_eq!(result.cost_micros, 5_228_000);
        }
    }
}

#[tokio::test]
async fn parseable_output_under_a_limit_or_refusal_is_priced_but_cannot_be_used() {
    for api in APIS {
        for (reason, stop, kind) in [
            ("length", StopReason::OutputLimit, ErrorKind::Truncated),
            ("content_filter", StopReason::Refusal, ErrorKind::Refused),
            ("refusal", StopReason::Refusal, ErrorKind::Refused),
        ] {
            let mut short = answer(api, "{}");
            match api {
                OpenAiApi::Responses if reason == "refusal" => {
                    short["output"][1]["content"]
                        .as_array_mut()
                        .unwrap()
                        .push(json!({"type":"refusal","refusal":"no"}));
                }
                OpenAiApi::Responses => {
                    let why = if reason == "length" {
                        "max_output_tokens"
                    } else {
                        reason
                    };
                    short["status"] = json!("incomplete");
                    short["incomplete_details"] = json!({"reason":why});
                }
                OpenAiApi::ChatCompletions if reason == "refusal" => {
                    short["choices"][0]["message"]["refusal"] = json!("no");
                }
                OpenAiApi::ChatCompletions => short["choices"][0]["finish_reason"] = json!(reason),
            }
            // The terminal and usage arrive beyond the stream budget.
            let body = format!("{}{short}", " ".repeat(MAX_STREAM_BYTES));
            let result = respond(api, 200, body).await.unwrap();
            metered(&result);
            assert_eq!(result.stop_reason, stop);
            assert_eq!(result.tool_calls().unwrap_err().kind, kind);
        }
    }
}

#[tokio::test]
async fn a_review_requires_one_answer_with_a_terminal() {
    for api in APIS {
        let mut missing = answer(api, "{}");
        let (object, key) = match api {
            OpenAiApi::Responses => (&mut missing, "status"),
            OpenAiApi::ChatCompletions => (&mut missing["choices"][0], "finish_reason"),
        };
        object.as_object_mut().unwrap().remove(key);
        let mut failed = answer(api, "{}");
        match api {
            OpenAiApi::Responses => failed["status"] = json!("failed"),
            OpenAiApi::ChatCompletions => failed["choices"][0]["finish_reason"] = json!("pending"),
        }
        for body in [
            missing.to_string(),
            failed.to_string(),
            String::from("{"),
            format!("{}{{}}", answer(api, "{}")),
        ] {
            assert_eq!(
                respond(api, 200, format!("{}{body}", " ".repeat(MAX_STREAM_BYTES)))
                    .await
                    .unwrap_err()
                    .kind,
                ErrorKind::InvalidResponse
            );
        }
        for status in [403, 429, 503] {
            assert!(respond(api, status, "{}".to_owned()).await.is_err());
        }
    }
}

#[tokio::test]
async fn a_review_cannot_settle_on_missing_or_inconsistent_usage() {
    for api in APIS {
        let (input, output) = token_fields(api);
        let mut value = answer(api, "{}");
        let usage = value["usage"].take();
        let mut missing = usage.clone();
        missing.as_object_mut().unwrap().remove(output);
        let mut wrong_type = usage.clone();
        wrong_type[input] = json!("200");
        let mut cached = usage.clone();
        cached[format!("{input}_details")]["cached_tokens"] = json!(201);
        let mut reasoning = usage.clone();
        reasoning[format!("{output}_details")]["reasoning_tokens"] = json!(-1);
        let mut inconsistent = usage;
        inconsistent["total_tokens"] = json!(1);
        for bad in [
            Value::Null,
            json!({(input):0, (output):0}),
            json!({(input):u64::MAX, (output):1}),
            missing,
            wrong_type,
            cached,
            reasoning,
            inconsistent,
        ] {
            value["usage"] = bad;
            let body = format!("{}{value}", " ".repeat(MAX_STREAM_BYTES));
            assert_eq!(
                respond(api, 200, body).await.unwrap_err().kind,
                ErrorKind::InvalidResponse
            );
        }
    }
}

#[tokio::test]
async fn only_a_sol_review_gets_the_larger_body_and_every_byte_counts() {
    let api = OpenAiApi::Responses;
    let mut body = answer(api, "{}").to_string().into_bytes();
    body.resize(MAX_STREAM_BYTES, b' ');
    let other = "gpt-6.2-sol-extra";
    assert!(
        respond_once(api, other, Reply::status(200).body(body.clone()))
            .await
            .is_ok()
    );
    body.push(b' ');
    let ordinary = Responder::start(vec![Reply::status(200).body(body.clone())]);
    let failure = provider_call::host_complete(
        &provider_builder().no_proxy().build().unwrap(),
        &local(&ordinary, api),
        None,
        "gpt-6.2-sol",
        request(),
        tilo_test_env::hang_bound(),
        crate::openai::Target::Standard,
    )
    .await
    .unwrap_err();
    assert_eq!(failure.model_error.kind, ErrorKind::InvalidResponse);
    assert_eq!(ordinary.drain_requests().len(), 1);
    assert_eq!(
        respond_once(api, other, Reply::status(200).body(body.clone()))
            .await
            .unwrap_err()
            .kind,
        ErrorKind::InvalidResponse
    );
    body.push(0xff);
    assert_eq!(
        respond_once(api, "gpt-6.2-sol", Reply::status(200).body(body.clone()))
            .await
            .unwrap_err()
            .kind,
        ErrorKind::InvalidResponse
    );
    body.pop();
    body.resize(provider_call::MAX_SOL_REVIEW_BYTES, b' ');
    let exact = Reply::status(200)
        .without_content_length()
        .body(body.clone());
    metered(&respond_once(api, "gpt-6.2-sol", exact).await.unwrap());
    body.push(b' ');
    let declared = Reply::status(200)
        .without_content_length()
        .header("Content-Length", &body.len().to_string());
    let actual = Reply::status(200).without_content_length().body(body);
    for reply in [declared, actual] {
        assert_eq!(
            respond_once(api, "gpt-6.2-sol", reply)
                .await
                .unwrap_err()
                .kind,
            ErrorKind::InvalidResponse
        );
    }
}

#[tokio::test]
async fn dropping_a_review_closes_its_only_request_and_a_broken_body_cannot_complete() {
    use tokio::sync::Notify;
    let started = Arc::new(Notify::new());
    let closed = Arc::new(Notify::new());
    let server = Responder::serve({
        let started = started.clone();
        let closed = closed.clone();
        move |peer| {
            if peer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n{") {
                started.notify_one();
                if peer.wait_for_close() {
                    closed.notify_one();
                }
            }
        }
    });
    tokio::select! {
        () = started.notified() => {},
        _ = whole(local(&server, OpenAiApi::Responses), "gpt-6.2-sol") => panic!("returned before the body finished"),
    }
    tilo_test_env::within("the review connection closes", closed.notified()).await;
    assert_eq!(server.drain_requests().len(), 1);
    let broken = Responder::serve(|peer| {
        let _ = peer.write(b"HTTP/1.1 200 OK\r\nContent-Length: 5000\r\n\r\n{");
    });
    assert_eq!(
        whole(local(&broken, OpenAiApi::Responses), "gpt-6.2-sol")
            .await
            .unwrap_err()
            .kind,
        ErrorKind::Transport
    );
    assert_eq!(broken.drain_requests().len(), 1);
}

#[test]
fn silence_deadlines_tools_and_compatible_servers_keep_streaming() {
    for api in APIS {
        let mut profile = ProviderProfile::hosted(ProviderProtocol::OpenAiCompatible);
        profile.openai_api = Some(api);
        let mut req = request();
        let mut turn = review(&profile, &req);
        turn.json_object = false;
        assert!(whole_review(&turn));
        turn.quiet = Some(QUIET);
        assert!(!whole_review(&turn));
        req.tool_choice = neutral::ToolChoice::Auto;
        assert!(!whole_review(&review(&profile, &req)));
        req.tool_choice = neutral::ToolChoice::None;
        req.tools.push(neutral::ToolDefinition {
            name: "noop".into(),
            description: "inert".into(),
            input_schema: json!({"type":"object"}),
        });
        assert!(!whole_review(&review(&profile, &req)));
        req.tools.clear();
        for address in [
            "https://api.openai.com.invalid/v1",
            "http://api.openai.com/v1",
            "https://api.openai.com:8443/v1",
            "https://proxy.invalid/v1/chat/completions",
        ] {
            profile.endpoint = address.to_owned();
            assert!(!whole_review(&review(&profile, &req)));
        }
    }
}

#[tokio::test]
async fn ordinary_chat_and_protected_compatible_calls_still_stream_previews() {
    for protected in [false, true] {
        let server = Responder::start(vec![
            Reply::status(200)
                .header("Content-Type", "text/event-stream")
                .body(ANSWER),
        ]);
        let profile = local(&server, OpenAiApi::ChatCompletions);
        let request = request();
        let turn = review(&profile, &request);
        let providers = PersonProviders::new().unwrap();
        let mut previews = Vec::new();
        let mut emit = |event| previews.push(event);
        let result = if protected {
            providers.complete_protected(turn, &mut emit).await
        } else {
            providers.complete(turn, &mut emit).await
        }
        .unwrap();
        assert_eq!(result.stop_reason, StopReason::EndTurn);
        assert!(
            matches!(previews.first(), Some(neutral::StreamEvent::TextDelta { text }) if text == "Now.")
        );
        let requests = server.drain_requests();
        assert_eq!(requests.len(), 1);
        let body: Value = serde_json::from_slice(&requests[0].body).unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["stream_options"]["include_usage"], true);
    }
}
