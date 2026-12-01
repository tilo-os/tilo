//! Unit and hermetic fake-Linq HTTP integration tests.

use std::sync::{Arc, Mutex};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use ed25519_dalek::SigningKey;
use http_body_util::{BodyExt as _, Full};
use hyper::{HeaderMap, Request, Response, StatusCode, header};
use hyper_util::rt::{TokioExecutor, TokioIo};
use serde_json::{Value, json};
use tilo_actions::InvocationId;
use tilo_actions::remote::{Caller, InvokeArgument, InvokeRequest, person_imessage};
use tilo_app_host::agents::telling::Outside as _;
use tilo_person_services::person_telling::{About, Insists, Kind, Mark, Teller as ToldBy, Told};
use tilo_server_protocol::WorkspaceId;
use tilo_server_protocol::config::ServerConfig;
use tilo_user_identity::{DeviceCapabilities, DeviceCert, RevocationList};
use tilo_workspace_service::workspaces::providers::{
    Answered, WorkspaceAnswers as _, WorkspaceCall,
};

use super::bridge::{
    LinqBridge, OutboundArtifact, OutboundMessage, OutboundQuestion, PersonBinding,
    extract_link_code,
};
use super::client::{
    BearerToken, ExperienceAction, IMessageAppLayout, LinqClient, MessageContent, MessagePart,
};
use super::markdown::{MAX_DECORATIONS, TextStyle, markdown_to_bubbles, render_single};
use super::webhook::{InboundEvent, Verifier, VerifyError, is_opt_out_keyword, parse_event};
use super::{ArtifactTarget, parse_static_binding};
use crate::device::keep::server::{KeptServer, ServerIdentity};

fn sign_webhook(secret: &str, id: &str, ts: i64, body: &[u8]) -> HeaderMap {
    let key_bytes = STANDARD
        .decode(secret.strip_prefix("whsec_").unwrap_or(secret))
        .unwrap();
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, &key_bytes);
    let mut content = format!("{id}.{ts}.").into_bytes();
    content.extend_from_slice(body);
    let sig = STANDARD.encode(ring::hmac::sign(&key, &content).as_ref());
    let mut headers = HeaderMap::new();
    headers.insert("webhook-id", id.parse().unwrap());
    headers.insert("webhook-timestamp", ts.to_string().parse().unwrap());
    headers.insert("webhook-signature", format!("v1,{sig}").parse().unwrap());
    headers
}

fn test_identity(seed: u8) -> (SigningKey, DeviceCert, ServerIdentity) {
    let root = SigningKey::from_bytes(&[seed; 32]);
    let dev = SigningKey::from_bytes(&[seed.wrapping_add(1); 32]);
    let mut cert = DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: dev.verifying_key().to_bytes(),
        device_label: "linq test".into(),
        capabilities: DeviceCapabilities::member(),
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
    let id = ServerIdentity {
        user_public_key: cert.user_public_key,
        device_signing_key: dev,
        device_cert: cert.clone(),
        revocations: RevocationList::new(),
    };
    (root, cert, id)
}

#[test]
fn markdown_rendering_elision_caps_and_chunking() {
    let md = "# Q4 Update\n\n🚀 **Revenue** is *up* and ~~old~~ `draft_v1` is gone.\n- [x] **Done**\n- [ ] Next";
    let b = render_single(md, None);
    assert!(!b.text.contains("**") && !b.text.contains("~~") && !b.text.contains('`'));
    assert!(
        b.text.starts_with("Q4 Update\n")
            && b.text.contains("☑ Done\n☐ Next")
            && b.text.contains("draft_v1")
    );
    let utf16: Vec<u16> = b.text.encode_utf16().collect();
    let labeled: Vec<(String, TextStyle)> = b
        .decorations
        .iter()
        .map(|d| {
            (
                String::from_utf16(&utf16[d.range[0]..d.range[1]]).unwrap(),
                d.style.unwrap(),
            )
        })
        .collect();
    for want in [
        ("Q4 Update", TextStyle::Bold),
        ("Revenue", TextStyle::Bold),
        ("up", TextStyle::Italic),
        ("old", TextStyle::Strikethrough),
        ("Done", TextStyle::Bold),
    ] {
        assert!(labeled.contains(&(want.0.into(), want.1)), "{labeled:?}");
    }

    let url = "https://tilo.sh/open/v1?w=ws1&app=so.tilo.sheets&record=r1";
    let b2 = render_single(
        &format!(
            "Check ***urgent*** numbers in [Q4 Budget]({url}) and [Docs](https://docs.tilo.sh)."
        ),
        Some(url),
    );
    assert_eq!(
        b2.text,
        "Check urgent numbers in Q4 Budget and Docs (https://docs.tilo.sh)."
    );
    let u2: Vec<u16> = b2.text.encode_utf16().collect();
    let styles: Vec<TextStyle> = b2
        .decorations
        .iter()
        .filter(|d| String::from_utf16(&u2[d.range[0]..d.range[1]]).unwrap() == "urgent")
        .filter_map(|d| d.style)
        .collect();
    assert_eq!(styles, vec![TextStyle::Bold, TextStyle::Italic]);

    let many = (0..130).fold(String::new(), |mut acc, i| {
        let _ = std::fmt::Write::write_fmt(&mut acc, format_args!("**w{i}** "));
        acc
    });
    assert_eq!(
        render_single(&many, None).decorations.len(),
        MAX_DECORATIONS
    );

    let long_md = (0..12)
        .map(|_| "a".repeat(1_500))
        .collect::<Vec<_>>()
        .join("\n\n");
    let bubbles = markdown_to_bubbles(&long_md, None);
    assert!(
        bubbles.len() >= 2
            && bubbles
                .iter()
                .all(|x| x.text.chars().count() <= super::markdown::MAX_TEXT_CHARS)
    );
}

#[test]
fn webhook_hmac_opt_out_bindings_and_event_parsing() {
    let secret = format!(
        "whsec_{}",
        STANDARD.encode(b"super-secret-signing-key-32bytes")
    );
    let verifier = Verifier::new(&secret).unwrap();
    let body = br#"{"event_id":"evt_1","event_type":"message.received","data":{}}"#;
    let now = 1_760_000_000_i64;
    let headers = sign_webhook(&secret, "msg_01", now, body);
    assert!(!verifier.verify(&headers, body, now + 10).unwrap().duplicate);
    assert!(verifier.verify(&headers, body, now + 15).unwrap().duplicate);
    assert_eq!(
        verifier.verify(&headers, br#"{"x":1}"#, now + 10),
        Err(VerifyError::BadSignature)
    );
    assert_eq!(
        verifier.verify(
            &sign_webhook(&secret, "msg_stale", now - 400, body),
            body,
            now
        ),
        Err(VerifyError::StaleTimestamp)
    );

    for yes in [
        "STOP",
        "UNSUBSCRIBE",
        "OPTOUT",
        "CANCEL",
        "END",
        "QUIT",
        "opt out",
        "OPT-OUT",
        "Opt  Out",
        "optout",
    ] {
        assert!(is_opt_out_keyword(yes), "{yes:?}");
    }
    for no in [
        "stop",
        "cancel that meeting",
        "please stop sending",
        "hello",
    ] {
        assert!(!is_opt_out_keyword(no), "{no:?}");
    }

    let hex_p = "ab".repeat(32);
    let parsed = parse_static_binding(&format!("{hex_p}:ws-home:+14155551234")).unwrap();
    assert_eq!(
        (parsed.workspace.as_str(), parsed.phone_number.as_str()),
        ("ws-home", "+14155551234")
    );
    assert!(parse_static_binding(&format!("{hex_p}:ws-home:4155551234")).is_err());
    let url = ArtifactTarget::Record {
        workspace: "ws-home".into(),
        app: "so.tilo.sheets".into(),
        record: "sheet/1".into(),
    }
    .universal_url("https://tilo.sh/");
    assert_eq!(
        url,
        "https://tilo.sh/open/v1?w=ws-home&app=so.tilo.sheets&record=sheet%2F1"
    );

    let msg_json = serde_json::to_vec(&json!({
        "event_id": "e1", "event_type": "message.received",
        "data": { "chat_id": "chat-1", "id": "m-1",
            "sender_handle": { "handle": "+14155551234", "is_me": false, "service": "iMessage" },
            "parts": [{ "type": "text", "value": "Update the Q4 sheet" }],
            "reply_to": { "message_id": "m-0" } }
    }))
    .unwrap();
    assert!(matches!(
        parse_event(&msg_json).unwrap().1,
        InboundEvent::MessageReceived(m) if m.chat_id == "chat-1" && m.sender_handle == "+14155551234"
            && m.text == "Update the Q4 sheet" && m.reply_to_message_id.as_deref() == Some("m-0")
    ));

    let poll_json = serde_json::to_vec(&json!({
        "event_id": "e2", "event_type": "poll.vote.added",
        "data": { "chat_id": "chat-1", "message_id": "poll-99",
            "voter": { "handle": "+14155551234", "is_me": false },
            "option": { "id": "opt-1", "text": "Send email" } }
    }))
    .unwrap();
    assert!(matches!(
        parse_event(&poll_json).unwrap().1,
        InboundEvent::PollVoteAdded(v) if v.message_id == "poll-99" && v.option_id == "opt-1"
    ));
}

#[derive(Clone, Debug)]
struct RecordedCall {
    method: String,
    path: String,
    body: Value,
}

async fn start_fake_linq() -> (
    String,
    Arc<Mutex<Vec<RecordedCall>>>,
    tokio::task::JoinHandle<()>,
) {
    let (calls, counter) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(1u64)));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let calls_srv = calls.clone();
    let task = tokio::spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let (calls, counter) = (calls_srv.clone(), counter.clone());
            tokio::spawn(async move {
                let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                    let (calls, counter) = (calls.clone(), counter.clone());
                    async move {
                        let (method, path) = (
                            req.method().as_str().to_owned(),
                            req.uri().path().to_owned(),
                        );
                        let auth_ok = req
                            .headers()
                            .get(header::AUTHORIZATION)
                            .and_then(|v| v.to_str().ok())
                            == Some("Bearer test-linq-token");
                        let raw = req.into_body().collect().await.unwrap().to_bytes();
                        let body: Value = if raw.is_empty() {
                            Value::Null
                        } else {
                            serde_json::from_slice(&raw).unwrap_or(Value::Null)
                        };
                        calls.lock().unwrap().push(RecordedCall {
                            method,
                            path: path.clone(),
                            body: body.clone(),
                        });
                        if !auth_ok {
                            return Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(StatusCode::UNAUTHORIZED)
                                    .body(Full::new(Bytes::from_static(b"unauthorized")))
                                    .unwrap(),
                            );
                        }
                        let seq = {
                            let mut n = counter.lock().unwrap();
                            let v = *n;
                            *n = n.saturating_add(1);
                            v
                        };
                        let resp = if path.ends_with("/phone_numbers") {
                            json!({
                                "phone_numbers": [{
                                    "id": "pn-1",
                                    "phone_number": "+16282900092",
                                    "line_status": "ACTIVE",
                                    "line_type": "iMessage",
                                    "reputation": { "state": "HEALTHY" }
                                }]
                            })
                        } else if path.ends_with("/polls") {
                            let opts: Vec<Value> = body["poll"]["options"]
                                .as_array()
                                .cloned()
                                .unwrap_or_default()
                                .into_iter()
                                .enumerate()
                                .map(
                                    |(i, o)| json!({ "id": format!("opt-{i}"), "text": o["text"] }),
                                )
                                .collect();
                            json!({ "message_id": format!("poll-{seq}"), "poll": { "options": opts } })
                        } else if path.ends_with("/messages") {
                            json!({ "chat_id": "chat-live-1", "message": { "id": format!("lmsg-{seq}") } })
                        } else {
                            json!({ "ok": true })
                        };
                        Ok(Response::builder()
                            .status(StatusCode::OK)
                            .header(header::CONTENT_TYPE, "application/json")
                            .body(Full::new(Bytes::from(serde_json::to_vec(&resp).unwrap())))
                            .unwrap())
                    }
                });
                let _ = hyper_util::server::conn::auto::Builder::new(TokioExecutor::new())
                    .serve_connection(TokioIo::new(stream), svc)
                    .await;
            });
        }
    });
    (format!("http://{addr}/api/partner/v3"), calls, task)
}

#[tokio::test(flavor = "multi_thread")]
async fn linq_client_sends_rich_text_updates_cards_in_place_and_creates_polls() {
    let (base_url, calls, _task) = start_fake_linq().await;
    let client = LinqClient::new(BearerToken::new("test-linq-token"), Some(&base_url)).unwrap();
    assert!(
        LinqClient::new(
            BearerToken::new("test-linq-token"),
            Some("http://api.linqapp.com/api/partner/v3")
        )
        .is_err()
    );

    let numbers = client.list_phone_numbers().await.unwrap();
    assert_eq!(
        (
            numbers.len(),
            numbers[0].phone_number.as_str(),
            numbers[0].reputation_state()
        ),
        (1, "+16282900092", "HEALTHY")
    );

    let b = render_single("Updated **Q4 Budget** live.", None);
    let sent = client
        .send_message(
            "+14155550199",
            Some("+16282900092"),
            MessageContent::parts(vec![MessagePart::Text {
                value: b.text,
                text_decorations: b.decorations,
            }]),
            true,
        )
        .await
        .unwrap();
    assert_eq!(sent.chat_id, "chat-live-1");
    assert!(!sent.message_id.is_empty());

    let url = ArtifactTarget::Record {
        workspace: "ws-personal".into(),
        app: "so.tilo.sheets".into(),
        record: "sheet-q4".into(),
    }
    .universal_url("https://tilo.sh");
    let exp =
        ExperienceAction::open_link("Q4 Budget", Some("Live Sheets"), Some("Open live"), &url);
    let card = client
        .send_to_chat(
            &sent.chat_id,
            MessageContent::experience(exp.clone()),
            false,
        )
        .await
        .unwrap();
    client
        .update_experience_card(
            &card.message_id,
            exp,
            IMessageAppLayout {
                caption: Some("Q4 Budget".into()),
                ..IMessageAppLayout::default()
            },
            Some("Q4 Budget"),
        )
        .await
        .unwrap();
    assert_eq!(
        client
            .send_poll(
                &sent.chat_id,
                &["Approve".into(), "Edit".into()],
                Some("tilo-q-1")
            )
            .await
            .unwrap()
            .options
            .len(),
        2
    );
    client.set_typing(&sent.chat_id, true).await.unwrap();
    client.set_typing(&sent.chat_id, false).await.unwrap();
    client.mark_read(&sent.chat_id).await.unwrap();

    let rec = calls.lock().unwrap().clone();
    assert!(rec.iter().any(|c| {
        c.path.ends_with("/messages")
            && c.body["force_notify"] == true
            && c.body["message"]["parts"][0]["text_decorations"][0]["style"] == "bold"
    }));
    assert!(
        rec.iter()
            .any(|c| c.path.ends_with("/update") && c.body["experience"]["params"]["url"] == url)
    );
    assert!(
        rec.iter()
            .any(|c| c.path.ends_with("/polls") && c.body["poll"]["idempotency_key"] == "tilo-q-1")
    );
    assert!(
        rec.iter()
            .any(|c| c.method == "POST" && c.path.ends_with("/typing"))
    );
    assert!(
        rec.iter()
            .any(|c| c.method == "DELETE" && c.path.ends_with("/typing"))
    );
}

async fn deliver_msg(
    bridge: &LinqBridge,
    secret: &str,
    wh_id: &str,
    chat: &str,
    handle: &str,
    text: &str,
) -> StatusCode {
    let payload = serde_json::to_vec(&json!({
        "event_id": wh_id, "event_type": "message.received",
        "data": { "chat_id": chat, "id": format!("m-{wh_id}"),
            "sender_handle": { "handle": handle, "is_me": false, "service": "iMessage" },
            "parts": [{ "type": "text", "value": text }] }
    }))
    .unwrap();
    let hdrs = sign_webhook(
        secret,
        wh_id,
        tilo_clock::unix_now_ms_i64() / 1_000,
        &payload,
    );
    bridge.handle_webhook(&hdrs, &payload).await.status
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[allow(
    clippy::too_many_lines,
    reason = "consolidated Linq bridge artifact card, linking, and provider test"
)]
async fn artifact_cards_secrets_privacy_4005_linking_and_action_provider() {
    for (raw, want) in [
        ("Connect Tilo K7M9-P4X2", Some("K7M9P4X2")),
        ("connect tilo: k7m9-p4x2!", Some("K7M9P4X2")),
        ("K7M9P4X2", Some("K7M9P4X2")),
        ("research", None),
        ("meetings", None),
        ("hello there", None),
    ] {
        assert_eq!(extract_link_code(raw).as_deref(), want, "{raw}");
    }

    let dir = tempfile::tempdir().unwrap();
    let (_, cert, identity) = test_identity(51);
    let server = KeptServer::start(
        test_server::on_loopback_relay(ServerConfig::default().on_loopback()),
        dir.path().to_path_buf(),
        identity,
    )
    .await
    .unwrap();
    let workspaces = server.workspaces().unwrap().clone();
    let (base, calls, _task) = start_fake_linq().await;
    let secret = format!(
        "whsec_{}",
        STANDARD.encode(b"test-webhook-secret-bytes-123456")
    );
    let client = LinqClient::new(BearerToken::new("test-linq-token"), Some(&base)).unwrap();
    let bridge = LinqBridge::for_test(
        client,
        Some(Verifier::new(&secret).unwrap()),
        workspaces.clone(),
        dir.path().join("linq-state.json"),
        "https://tilo.sh".into(),
        None,
    );
    bridge.register_provider();

    let (person_bytes, grandma, other) = ([0x42_u8; 32], [0x11_u8; 32], [0x22_u8; 32]);
    let binding = PersonBinding {
        person_hex: hex::encode(person_bytes),
        workspace: "ws-personal".into(),
        phone_number: "+14155550199".into(),
        chat_id: Some("chat-live-1".into()),
        opted_out: false,
    };
    bridge.bind_person(binding.clone());

    let sheet_artifact = OutboundArtifact {
        target: ArtifactTarget::Record {
            workspace: "ws-personal".into(),
            app: "so.tilo.sheets".into(),
            record: "sheet-q4".into(),
        },
        title: "Q4 Budget".into(),
        subtitle: "Live Sheets · Tap to co-edit in Tilo".into(),
    };
    let msg1 = OutboundMessage {
        id: "m1".into(),
        conversation: "dm-test".into(),
        text: "Updated **Q4 Budget** with 4 new rows.".into(),
        parent: None,
        artifact: Some(sheet_artifact.clone()),
        question: None,
    };
    bridge
        .deliver_assistant_message(&binding, "ws-personal", &msg1)
        .await;
    let msg2 = OutboundMessage {
        id: "m2".into(),
        text: "Recalculated *totals*.".into(),
        ..msg1
    };
    bridge
        .deliver_assistant_message(&binding, "ws-personal", &msg2)
        .await;

    let secret_msg = OutboundMessage {
        id: "m3".into(),
        conversation: "dm-test".into(),
        text: "I need your Stripe API key.".into(),
        parent: None,
        artifact: None,
        question: Some(OutboundQuestion {
            is_secret: true,
            waiting: true,
            options: Vec::new(),
        }),
    };
    bridge
        .deliver_assistant_message(&binding, "ws-personal", &secret_msg)
        .await;

    let private_told = Told {
        seq: 1,
        id: "t-1".into(),
        at_ms: 1_760_000_020_000,
        kind: Kind::News,
        from: Some(ToldBy {
            agent: "assistant".into(),
            name: "Assistant".into(),
        }),
        title: "Top Secret Board Memo".into(),
        words: "CONFIDENTIAL_SHOULD_NOT_LEAVE_SERVER".into(),
        about: Some(About {
            workspace: "ws-personal".into(),
            app: "so.tilo.word-processor".into(),
            record: "doc-board".into(),
            resource: "document".into(),
        }),
        mark: Mark::default(),
        reaches: true,
        outside: false,
        insists: Some(Insists {
            every_secs: 60,
            times: 3,
            raised: 1,
            next_at_ms: Some(1_760_000_080_000),
        }),
        ..Told::default()
    };
    assert_eq!(bridge.tell(person_bytes, private_told).await, 1);

    let first_card_idx = calls
        .lock()
        .unwrap()
        .iter()
        .position(|c| c.body["message"]["experience"]["name"] == "link")
        .unwrap();
    let first_card_id = format!("lmsg-{}", first_card_idx.saturating_add(1));
    let fail_body = serde_json::to_vec(&json!({
        "event_id": "evt-fail-4005", "event_type": "message.failed",
        "data": { "chat_id": "chat-live-1", "message_id": first_card_id, "error_code": 4005, "error_message": "unsupported" }
    }))
    .unwrap();
    let hdrs = sign_webhook(
        &secret,
        "wh-fail-1",
        tilo_clock::unix_now_ms_i64() / 1_000,
        &fail_body,
    );
    assert_eq!(
        bridge.handle_webhook(&hdrs, &fail_body).await.status,
        StatusCode::OK
    );

    let rec = calls.lock().unwrap().clone();
    assert_eq!(
        rec[0].body["message"]["parts"][0]["value"],
        "Updated Q4 Budget with 4 new rows."
    );
    assert_eq!(
        rec[0].body["message"]["parts"][0]["text_decorations"][0]["style"],
        "bold"
    );
    let sheet_url = "https://tilo.sh/open/v1?w=ws-personal&app=so.tilo.sheets&record=sheet-q4";
    assert_eq!(
        rec[1].body["message"]["experience"]["params"]["url"],
        sheet_url
    );
    assert!(
        rec.iter()
            .any(|c| c.path.ends_with("/update")
                && c.body["experience"]["params"]["url"] == sheet_url)
    );
    assert!(
        rec.iter()
            .any(|c| c.body["message"]["experience"]["params"]["url"]
                == "https://tilo.sh/open/v1?w=ws-personal&item=m3")
    );
    let all_json = serde_json::to_string(&rec.iter().map(|c| &c.body).collect::<Vec<_>>()).unwrap();
    assert!(
        !all_json.contains("CONFIDENTIAL_SHOULD_NOT_LEAVE_SERVER")
            && !all_json.contains("Top Secret Board Memo")
    );
    assert!(rec.iter().any(|c| c.body["force_notify"] == true));
    assert!(rec.iter().any(|c| {
        c.body["message"]["parts"][0]["type"] == "link"
            && c.body["message"]["parts"][0]["value"] == sheet_url
    }));

    // Self-service pairing: Flow 1 (app -> iMessage), phone detachment, disconnect, STOP silence, Flow 2 (iMessage -> app).
    let started = bridge
        .begin_link(grandma, "ws-grandma".into())
        .await
        .unwrap();
    assert_eq!(started.assistant_number.as_deref(), Some("+16282900092"));
    let pending = started.pending.unwrap();
    assert!(pending.code.len() == 9 && pending.sms_url.starts_with("sms:+16282900092?&body="));
    assert_eq!(
        deliver_msg(
            &bridge,
            &secret,
            "wh-p1",
            "chat-g",
            "+14155550199",
            &pending.message_body
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(
        bridge.status(grandma).await.connected_phone.as_deref(),
        Some("+14155550199")
    );
    assert!(calls.lock().unwrap().iter().any(|c| {
        c.path.ends_with("/chats/chat-g/messages")
            && c.body["message"]["parts"][0]["value"]
                .as_str()
                .is_some_and(|s| s.contains("now connected"))
    }));

    let other_body = bridge
        .begin_link(other, "ws-other".into())
        .await
        .unwrap()
        .pending
        .unwrap()
        .message_body;
    assert_eq!(
        deliver_msg(
            &bridge,
            &secret,
            "wh-p2",
            "chat-g",
            "+14155550199",
            &other_body
        )
        .await,
        StatusCode::OK
    );
    assert!(bridge.status(grandma).await.connected_phone.is_none());
    assert_eq!(
        bridge.status(other).await.connected_phone.as_deref(),
        Some("+14155550199")
    );
    assert!(bridge.disconnect(other).connected_phone.is_none());

    let before_stop = calls.lock().unwrap().len();
    assert_eq!(
        deliver_msg(
            &bridge,
            &secret,
            "wh-stop",
            "chat-stop",
            "+14155550999",
            "STOP"
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(calls.lock().unwrap().len(), before_stop);

    assert_eq!(
        deliver_msg(
            &bridge,
            &secret,
            "wh-h1",
            "chat-f2",
            "+491701234567",
            "Hello!"
        )
        .await,
        StatusCode::OK
    );
    let claim_url = calls
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|c| c.path.ends_with("/chats/chat-f2/messages"))
        .and_then(|c| c.body["message"]["parts"][1]["value"].as_str())
        .unwrap()
        .to_owned();
    let token = claim_url
        .strip_prefix("https://tilo.sh/open/v1?connect=imessage&token=")
        .unwrap()
        .to_owned();
    let after_h1 = calls.lock().unwrap().len();
    assert_eq!(
        deliver_msg(
            &bridge,
            &secret,
            "wh-h2",
            "chat-f2",
            "+491701234567",
            "Anyone there?"
        )
        .await,
        StatusCode::OK
    );
    assert_eq!(calls.lock().unwrap().len(), after_h1);

    assert_eq!(
        bridge.inspect_claim(&token).unwrap().phone_number,
        "+491701234567"
    );
    assert!(bridge.status(grandma).await.connected_phone.is_none());
    let confirmed = bridge
        .confirm_claim(grandma, "ws-grandma".into(), token.clone())
        .await
        .unwrap();
    assert_eq!(
        (
            confirmed.connected_phone.as_deref(),
            confirmed.workspace.as_deref()
        ),
        (Some("+491701234567"), Some("ws-grandma"))
    );
    assert!(
        bridge.inspect_claim(&token).is_err()
            && bridge
                .confirm_claim(other, "ws-other".into(), token)
                .await
                .is_err()
    );

    // Verify `so.tilo.assistant / assistant.imessage` WorkspaceAnswers dispatch end-to-end.
    let ws_id = WorkspaceId::new();
    let caller = Caller::authenticated(cert.user_public_key, cert.device_public_key)
        .in_workspace(ws_id.to_string());
    let call = WorkspaceCall {
        workspace: Some(ws_id),
        caller: &caller,
        certificate: Some(&cert),
    };
    let req = InvokeRequest {
        invocation: InvocationId::new(),
        target: person_imessage::target(person_imessage::BEGIN_LINK),
        argument: InvokeArgument::None,
        context: None,
        confirmation: None,
        revision: None,
        on_behalf_of: None,
        wait_ms: None,
        appearance: None,
        signed: None,
        asks: false,
    };
    let Answered::Value(val) = bridge.answer(call, &req).await.unwrap() else {
        panic!("expected immediate value from assistant.imessage#begin-pairing");
    };
    let st: person_imessage::IMessageStatus = serde_json::from_value(val).unwrap();
    assert!(st.available && st.pending.is_some());

    server.shutdown().await;
}
