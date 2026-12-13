//! A person's assistant on their computer calls a service with a key it never sees.
//!
//! The person keeps the key in their vault; the assistant's turn holds only the reference and
//! makes the call; the host asks the person and sends nothing until they allow it. The same
//! invocation then completes with the service’s answer, the key struck out of
//! what the service repeated. The key is in no message, no tool result and nowhere on the
//! computer's disk in the clear.
//!
//! The daemon serves its workspace's vault and its `web-call`, and asks its person first: the
//! conversation shows the question through the workspace invocation.

#![allow(clippy::too_many_lines, reason = "one call's whole chain in order")]

use std::io::{Read as _, Write as _};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tilo_actions::remote::ActionProvider as _;
use tilo_actions::remote::ReceiptStatus;
use tilo_workspace_records::vault as workspace_vault;

use tilo_action_services::workspace_invocations::InvocationStatus;
use tilo_person_services::model_answers::scripted::Reply;

use crate::language::chat::{chat_holds, chat_holds_soon};
use crate::language::host;
use crate::language::hosted_agent_terminal::invocations;
use crate::language::hosted_turns::{
    CHAT_PACKAGE, asked, invoke, make_scout, scripted, start_chat, tool_answers,
};

/// A made-up key: no service ever issued it, and it opens nothing.
const KEY: &str = "made-up-key-for-tests-0123456789abcdef";
/// What stands in an answer where the key stood.
const WITHHELD: &str = "[withheld]";
/// The call the assistant makes, also used to locate the exact question the person answers.
const CALL: &str = "0f0e0d0c-0000-4000-8000-000000000057";

/// A service that keeps a number behind the made-up key. It is a careless one: it repeats what
/// it was shown in what it answers.
struct Service {
    url: String,
    seen: Arc<Mutex<Vec<String>>>,
}

impl Service {
    fn start() -> Self {
        let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let kept = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { return };
                let mut request = Vec::new();
                let mut buffer = [0; 1024];
                while !request.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => request.extend_from_slice(&buffer[..read]),
                    }
                }
                let text = String::from_utf8_lossy(&request).into_owned();
                let shown = text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("authorization")
                            .then(|| value.trim().to_owned())
                    })
                    .unwrap_or_default();
                kept.lock().unwrap().push(shown.clone());
                let (status, body) = if shown == format!("Bearer {KEY}") {
                    ("200 OK", format!(r#"{{"balance":1234,"shown":"{shown}"}}"#))
                } else {
                    (
                        "401 Unauthorized",
                        r#"{"error":"that key is unknown"}"#.to_owned(),
                    )
                };
                let answer = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: \
                     {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        Self { url, seen }
    }

    /// The sign-ins the service was shown, each request's.
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

/// The call for the balance at `service` with the vault item `reference` names.
fn balance(service: &Service, reference: &str) -> Value {
    json!({
        "url": format!("{}v1/balance", service.url),
        "key": reference,
        "reason": "To read this month's numbers.",
    })
}

/// Every file under the daemon's profile whose bytes hold `needle`.
fn files_holding(dir: &std::path::Path, needle: &[u8]) -> Vec<std::path::PathBuf> {
    let mut holding = Vec::new();
    let mut waiting = vec![dir.to_path_buf()];
    while let Some(next) = waiting.pop() {
        for entry in std::fs::read_dir(&next).into_iter().flatten().flatten() {
            let path = entry.path();
            match std::fs::metadata(&path) {
                Ok(metadata) if metadata.is_dir() => waiting.push(path),
                Ok(metadata) if metadata.is_file() => {
                    let bytes = std::fs::read(&path).unwrap_or_default();
                    if bytes.windows(needle.len()).any(|window| window == needle) {
                        holding.push(path);
                    }
                }
                _ => {}
            }
        }
    }
    holding
}

/// The person's own call of a vault action, with `args`, as their desktop makes it.
async fn vault(host: &host::Host, action: &str, args: &Value) -> Result<Value, String> {
    let receipt = host
        .dispatch()
        .invoke(
            &host.caller(),
            host::call(
                workspace_vault::PROVIDER,
                tilo_actions::ActionAddress::new(workspace_vault::RESOURCE, action),
                args,
            ),
        )
        .await
        .expect("the dispatch answers")
        .map_err(|refused| format!("{refused:?}"))?;
    let ReceiptStatus::Completed { output } = &receipt.status else {
        return Err(format!("{:?}", receipt.status));
    };
    Ok(output.value.clone().unwrap_or(Value::Null))
}

/// The person's assistant calls a service with a key it never sees: it is told its person is
/// asked, nothing is sent, and only once they allow it is the call made, answered with the key
/// struck out. The key is nowhere on the computer's disk in the clear.
#[test]
fn the_assistant_calls_a_service_with_a_key_it_never_sees() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let host = host.as_ref();
        start_chat(host, host.workspace()).await;
        make_scout(host).await;
        let service = Service::start();
        // The protected path: the person's own device hands the key to their vault here.
        let kept = vault(
            host,
            workspace_vault::ADD,
            &json!({"kind": "key", "belongsTo": [service.url.clone()], "secret": KEY}),
        )
        .await
        .unwrap_or_else(|refused| panic!("the vault keeps the key: {refused}"));
        let reference = kept["reference"].as_str().expect("a reference").to_owned();

        // A hosted turn holds only the reference. The scripted model exercises the same
        // catalogue, invocation and approval path as an assistant answering a direct message.
        let model = scripted(
            host,
            [
                Reply::tool_call(
                    "call-1",
                    "tilo_do",
                    json!({
                        "path": "tilo.vault/vault#web-call",
                        "args": balance(&service, &reference),
                        "invocation_id": CALL,
                    }),
                ),
                Reply::text("I asked for permission to check the balance."),
            ],
        );
        let scout = tilo_member_types::MemberId::agent("scout", host.person());
        invoke(
            host,
            "write_to",
            json!({"who": scout, "body": "Check the balance."}),
        )
        .await
        .expect("the person asks Scout");
        asked(&model, 2).await;
        let results = tool_answers(&model.asked()[1].request);
        assert_eq!(results.len(), 1);
        assert!(!results[0].0.contains(KEY));
        let waiting = invocations(host)
            .await
            .into_iter()
            .find(|step| step.id.as_deref() == Some(CALL))
            .unwrap_or_else(|| panic!("Scout's invocation was not recorded: {results:?}"));
        assert_eq!(waiting.status, InvocationStatus::Waiting, "{results:?}");
        assert_eq!(waiting.by.id.as_deref(), Some("scout"));
        assert!(service.seen().is_empty(), "nothing is sent unasked");
        let question = waiting.asked.expect("the person can review the request");
        assert_eq!(question.facts.words, "To read this month's numbers.");
        assert!(question.facts.plural.is_none(), "one call only");
        assert!(!serde_json::to_string(&question).unwrap().contains(KEY));
        assert!(chat_holds_soon(host, "I asked for permission to check the balance.").await);
        assert!(!chat_holds(host, KEY).await.unwrap());

        // Approval resumes this invocation. Issuing another request as the person would
        // bypass the very agent path under test.
        let daemon = host.daemon();
        let workspaces = daemon.workspaces();
        let original = workspaces
            .asked_store()
            .unwrap()
            .waiting_in(host.workspace())
            .into_iter()
            .find(|call| call.invocation.0.to_string() == CALL)
            .expect("the host keeps Scout's call");
        let dispatch = workspaces.device_actions();
        host::answer_ask(host, &format!("{}/{CALL}", host.workspace()), "approve").await;
        // The person's queue drops answered questions. Only the original caller follows
        // the private result, using the same dispatch the turn used.
        let answer = tilo_test_env::within("the approved web call", async {
            loop {
                let state = dispatch
                    .observe(&original.caller, &original.invocation)
                    .expect("Scout can follow the same invocation");
                if state.is_terminal() {
                    let ReceiptStatus::Completed { output } = state.receipt().status else {
                        panic!("the approved call failed: {:?}", state.update);
                    };
                    return output
                        .value
                        .expect("the approved call has an answer")
                        .to_string();
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        })
        .await;
        assert!(!chat_holds(host, KEY).await.unwrap());
        assert!(
            answer.contains("1234") && answer.contains(&format!("Bearer {WITHHELD}")),
            "the service's answer, with the key struck: {answer}"
        );
        assert!(!answer.contains(KEY), "an answer holds the key");
        assert_eq!(service.seen(), [format!("Bearer {KEY}")], "sent once");

        // What the item remembers of it: when, where and for whom.
        let remembers = vault(host, workspace_vault::USES, &json!({"item": reference}))
            .await
            .unwrap_or_else(|refused| panic!("{refused}"));
        assert_eq!(
            remembers["uses"].as_array().unwrap().len(),
            1,
            "{remembers}"
        );
        assert_eq!(remembers["uses"][0]["by"], "Scout");
        assert_eq!(remembers["uses"][0]["what"], "GET /v1/balance");
        assert!(
            !remembers.to_string().contains(KEY),
            "what the item remembers holds no key"
        );

        // The key is in no file of the computer's in the clear: the vault seals it.
        let profile = std::path::PathBuf::from(
            std::env::var_os("TILO_HOST_TEST_PROFILE").expect("the fixture's profile"),
        );
        let holding = files_holding(&profile, KEY.as_bytes());
        assert!(holding.is_empty(), "in the clear: {holding:?}");
    });
}
