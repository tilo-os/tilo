//! A person's Chat in the workspace their computer daemon hosts: an agent's session joined
//! before the chat was made lists it and posts into it, a chat the workspace began with is
//! posted into the same way, a batch of posts is one step a single undo takes back, and what
//! the agent posted is held in the workspace's records.
//!
//! The daemon runs its workspace's apps (a tilolang app's windowless instance per app), so a
//! test reaches the app, its records are read as either side of the app reads them, and its
//! actions run. A test that lists or acts on Chat before that piece runs stops at the app's
//! start. Chat starts empty, so the channel is one the test makes, as a person makes one.

use serde_json::{Value, json};

use crate::language::host;

mod direct;

const CHAT: &str = tilo_app_id::apps::CHAT;
/// Chat's package under the tree's `apps/tl`, which the device installs to run it: the start a
/// test makes reaches the app's windowless instance.
pub(crate) const CHAT_PACKAGE: &str = "chat";
/// The channel a test makes in the workspace's chat, and posts into.
pub(crate) const CHANNEL: &str = "chat";
/// The app's own resource: where it publishes its history verbs, which is how a page reads who
/// wrote a row and takes steps back.
const CHAT_RESOURCE: &str = "tl:so.tilo.chat";
/// What the agent says in the chat.
const TEXT: &str = "Hello from the agent";

/// The text of an MCP tool's result, and whether it failed.
pub(crate) fn said(result: &Value) -> (String, bool) {
    let text = result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (text, result["isError"].as_bool().unwrap_or(false))
}

/// The field `name` of a tool's answer, from its typed answer or the JSON beside it.
fn field(result: &Value, name: &str) -> Value {
    if let Some(typed) = result["structuredContent"].get(name) {
        return typed.clone();
    }
    result["content"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|part| part["text"].as_str())
        .find_map(|text| serde_json::from_str::<Value>(text).ok())
        .and_then(|value| value.get(name).cloned())
        .unwrap_or(Value::Null)
}

/// Whether one of the workspace's Chat records holds `needle`: the record as the app's readers
/// lay it out, which is what a page following the chat is sent.
pub(crate) async fn chat_holds(host: &host::Host, needle: &str) -> Result<bool, String> {
    chat_holds_in(host, host.workspace(), needle).await
}

async fn chat_holds_in(host: &host::Host, workspace: &str, needle: &str) -> Result<bool, String> {
    let daemon = host.daemon();
    let workspaces = daemon.workspaces();
    let routes = tilo_test_env::within(
        "the daemon's records of the workspace",
        workspaces.document_routes(workspace),
    )
    .await
    .map_err(|error| error.to_string())?;
    for (app, record) in routes.into_iter().filter(|(app, _)| app == CHAT) {
        let held = tilo_test_env::within(
            "the daemon's record of the chat",
            workspaces.resource_document(workspace, &app, &record),
        )
        .await
        .map_err(|error| error.to_string())?;
        if held.is_some_and(|bytes| bytes.windows(needle.len()).any(|w| w == needle.as_bytes())) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`chat_holds`] asked again until the record holds `needle`: a write the API answered for
/// reaches the daemon's record as the app's changes do, which may still be on their way as the
/// answer comes.
pub(crate) async fn chat_holds_soon(host: &host::Host, needle: &str) -> bool {
    chat_holds_soon_in(host, host.workspace(), needle).await
}

pub(crate) async fn chat_holds_soon_in(host: &host::Host, workspace: &str, needle: &str) -> bool {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        match chat_holds_in(host, workspace, needle).await {
            Ok(true) => return true,
            Ok(false) => {}
            Err(error) => panic!("{error}"),
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// Whether what the app's records of `workspace` *stand at* now holds `needle`: each record's
/// document as it stands, not the bytes of the history it was written in, which a take-back
/// leaves as they were. [`None`] when the app keeps no record that reads, so a caller cannot
/// mistake a record that was never read for one holding nothing.
pub(crate) async fn chat_stands_with(
    host: &host::Host,
    needle: &str,
) -> Result<Option<bool>, String> {
    let daemon = host.daemon();
    let workspaces = daemon.workspaces();
    let workspace = host.workspace();
    let routes = workspaces
        .document_routes(workspace)
        .await
        .map_err(|error| error.to_string())?;
    let mut read = false;
    for (app, record) in routes.into_iter().filter(|(app, _)| app == CHAT) {
        let Some(bytes) = workspaces
            .resource_document(workspace, &app, &record)
            .await
            .map_err(|error| error.to_string())?
        else {
            continue;
        };
        let doc = automerge::Automerge::load(&bytes).map_err(|error| error.to_string())?;
        read = true;
        if format!("{:?}", doc.hydrate(None)).contains(needle) {
            return Ok(Some(true));
        }
    }
    Ok(read.then_some(false))
}

/// [`chat_stands_with`] asked again until what the app's records stand at stops holding
/// `needle`: an undo the API answered for reaches the daemon's record as the app's changes
/// do. It asks what the record stands at, never its history's bytes, which a take-back
/// leaves as they were.
pub(crate) async fn chat_stops_holding(host: &host::Host, needle: &str) -> bool {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        match chat_stands_with(host, needle).await {
            Ok(Some(true) | None) => {}
            Ok(Some(false)) => return true,
            Err(error) => panic!("{error}"),
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
}

/// The person's app started in their workspace with no window, as the daemon runs its
/// workspace's apps: its instance opens its own record there and answers its actions.
pub(crate) async fn opens(host: &host::Host) -> Result<(), String> {
    host::start_app(host, CHAT)
        .await
        .map(drop)
        .map_err(|refused| format!("{refused:?}"))
}

/// What `result`, a tool's answer to a call that made something, names it by: the resource
/// inside the app, as the app's paths take it.
pub(crate) fn made(result: &Value) -> String {
    let made = field(result, "resources");
    made.as_array()
        .and_then(|made| made.first())
        .and_then(|made| {
            made.as_str()
                .map(|made| {
                    made.strip_prefix(&format!("tl:{CHAT}:"))
                        .unwrap_or(made)
                        .to_owned()
                })
                .or_else(|| made.get("id").and_then(Value::as_str).map(str::to_owned))
        })
        .unwrap_or_else(|| panic!("the call names what it made: {result}"))
}

/// The agent makes the channel `name` in the workspace's chat, and names it by the id a post
/// into it goes to.
pub(crate) async fn made_channel(agent: &host::Agent, name: &str) -> String {
    let answer = agent
        .tool_structured(
            "tilo_do",
            &json!({"path": "so.tilo.chat#new_channel", "args": {"name": name}}),
        )
        .await;
    let (text, failed) = said(&answer);
    assert!(!failed, "the channel is made: {text}");
    made(&answer)
}

/// The agent posts `text` in `channel`, in the workspace's chat.
async fn post(agent: &host::Agent, channel: &str, text: &str) -> (String, bool) {
    said(
        &agent
            .tool(
                "tilo_do",
                &json!({"path": format!("so.tilo.chat/{channel}#send"),
                        "args": {"body": text}}),
            )
            .await,
    )
}

/// A listing of Chat that shows the workspace's channel: asked again until the app serves it,
/// as a listing written while another device's record is on its way is.
async fn listed_by_agent(agent: &host::Agent) -> (String, bool) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let (text, failed) = said(&agent.tool("tilo_ls", &json!({"path": "chat"})).await);
        if !failed {
            let shows = text.contains(CHANNEL);
            return (text, shows);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the chat is never listed: {text}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// [`listed_by_agent`], through the key's MCP session in `workspace`: a key reaching every
/// workspace names the one it acts in, as the API's account session asks.
async fn listed_by_key(key: &host::Key, workspace: &str) -> (String, bool) {
    let deadline = tilo_test_env::hang_deadline();
    loop {
        let (text, failed) = said(
            &key.tool("tilo_ls", &json!({"workspace": workspace, "path": "chat"}))
                .await,
        );
        if !failed {
            let shows = text.contains(CHANNEL);
            return (text, shows);
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the chat is never listed: {text}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
}

/// An agent's session joined the workspace before a page opened Chat there: the agent lists
/// the channel the page's chat is made with, posts into it, and the page sees what it said,
/// signed by the agent's session.
#[test]
fn an_agent_posts_to_chat_a_page_made_after_it_joined() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let agent = host.agent();
        // A first call makes the device's actions join the workspace, before Chat exists there:
        // a listing writes nothing.
        let _ = agent.tool("tilo_ls", &json!({"path": "chat"})).await;

        // The person's page opens Chat in the workspace, and makes its channel.
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the person's page opens Chat: {status}"));
        let channel = made_channel(&agent, CHANNEL).await;

        let (listed, shows) = listed_by_agent(&agent).await;
        assert!(shows, "the listing shows the page's channel: {listed}");

        let (posted, failed) = post(&agent, &channel, TEXT).await;
        assert!(!failed, "the post runs: {posted}");

        // The page follows the chain and reads what the agent said. Its history names the
        // writer by its session, not by the key the session acts under.
        assert!(
            chat_holds_soon(host.as_ref(), TEXT).await,
            "the chat holds the agent's message"
        );
        let history = history_of(host.as_ref()).await;
        assert!(
            history.contains("mcp"),
            "the message's byline names the agent's session, not its key: {history}"
        );
    });
}

/// Chat's own history of its conversations root, as its `history` verb answers it: each version
/// with who made it, which is what a message's byline reads.
async fn history_of(host: &host::Host) -> String {
    let (history, failed) = said(
        &host
            .agent()
            .tool(
                "tilo_do",
                &json!({"path": format!("so.tilo.chat/{CHAT_RESOURCE}#history"), "args": {}}),
            )
            .await,
    );
    assert!(!failed, "Chat lists its history: {history}");
    history
}

/// The person's workspace began with Chat, written before any key's session entered it: the
/// key's agent lists it and posts into it as the person's own desktop does.
#[test]
fn an_agent_posts_to_chat_a_persons_own_workspace_began_with() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the person's workspace starts Chat: {status}"));
        let agent = host.agent();
        let channel = made_channel(&agent, CHANNEL).await;

        let key = host.key("Visa backend");
        let (listed, shows) = listed_by_key(&key, host.workspace()).await;
        assert!(shows, "the listing shows the workspace's channel: {listed}");

        let (posted, failed) = said(
            &key.tool(
                "tilo_do",
                &json!({"workspace": host.workspace(),
                        "path": format!("so.tilo.chat/{channel}#send"),
                        "args": {"body": TEXT}}),
            )
            .await,
        );
        assert!(!failed, "the post lands in the workspace's chat: {posted}");
        assert!(
            chat_holds_soon(host.as_ref(), TEXT).await,
            "the post is in the workspace's chat"
        );
    });
}

/// How many posts one call carries: the most a call takes.
const BATCH: usize = 32;

/// A batch of posts through one call is applied in one call, and one undo takes the whole
/// batch back. Each step of a `calls` batch is an invocation of its own
/// (`batch_invocation`, `crates/core/tilo-mcp/src/mcp_step.rs`), so the undo names how many
/// of its steps to take back: the batch's.
#[test]
fn a_batch_of_posts_is_one_step_and_one_undo_takes_it_back() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the person's workspace starts Chat: {status}"));
        let agent = host.agent();
        let channel = made_channel(&agent, CHANNEL).await;

        let unrelated = ["earlier lighthouse", "earlier orchard"];
        for body in unrelated {
            assert!(!post(&agent, &channel, body).await.1);
        }
        let posts: Vec<Value> = (0..BATCH)
            .map(|at| {
                json!({"path": format!("so.tilo.chat/{channel}#send"),
                       "args": {"body": format!("bulk {at}")}})
            })
            .collect();
        // The batch is one step of 32 invocations: the test asserts each step's outcome, so it
        // names how long it waits for the app.
        let batch_answer = agent
            .tool("tilo_do", &json!({"calls": posts, "wait_ms": 60_000}))
            .await;
        let (batched, failed) = said(&batch_answer);
        assert!(!failed, "the batch is applied in one call: {batched}");
        let mut kept = 0;
        for at in 0..BATCH {
            if chat_holds_soon(host.as_ref(), &format!("bulk {at}")).await {
                kept += 1;
            }
        }
        assert_eq!(kept, BATCH, "every post of the batch is kept");

        // One step: the record's own history takes the whole batch back. The call is held
        // until the undo has ended, so a batch this size is given the time it takes; the
        // helpers' deadlines name it if it never ends. `tilo_do` answers `pending` past its
        // wait, and the step the undo takes is the batch's own: a full batch on a loaded
        // machine exceeds the default.
        let undo_answer = agent
            .tool(
                "tilo_do",
                &json!({"path": format!("so.tilo.chat/{CHAT_RESOURCE}#undo"),
                        "args": {"steps": BATCH},
                        "wait_ms": 60_000}),
            )
            .await;
        let (undone, failed) = said(&undo_answer);
        assert!(!failed, "the undo is applied: {undone}");
        assert!(
            chat_stops_holding(host.as_ref(), "bulk 0").await,
            "one undo takes the batch back"
        );
        assert_eq!(
            chat_stands_with(host.as_ref(), "bulk ").await,
            Ok(Some(false))
        );
        for body in unrelated {
            assert_eq!(chat_stands_with(host.as_ref(), body).await, Ok(Some(true)));
        }
    });
}

/// The chat's posts the record answered for are held in the workspace's records, which is what
/// a daemon started again on them reads.
#[test]
fn the_chats_api_posts_are_held_in_the_workspaces_records() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the person's workspace starts Chat: {status}"));
        let agent = host.agent();
        let channel = made_channel(&agent, CHANNEL).await;
        let key = host.key("Lounge");
        let mut posted = Vec::new();
        for index in 0..4 {
            let text = format!("#{index} posted before the restart");
            let (answer, failed) = said(
                &key.tool(
                    "tilo_do",
                    // This test asserts the post's outcome, so it names how long it waits for
                    // the app: a client that names no wait is answered pending as before.
                    &json!({"workspace": host.workspace(),
                            "path": format!("so.tilo.chat/{channel}#send"),
                            "args": {"body": text},
                            "wait_ms": 60_000}),
                )
                .await,
            );
            assert!(!failed, "post {index} lands: {answer}");
            posted.push(text);
        }
        for text in &posted {
            assert!(
                chat_holds_soon(host.as_ref(), text).await,
                "the workspace holds {text:?}, which the API answered for"
            );
        }

        // They are the workspace's records, not the daemon's memory: a computer that starts
        // again on them still holds every post, and its Chat runs again on them.
        drop(key);
        drop(agent);
        host.restart().await;
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the person's workspace starts Chat: {status}"));
        for text in &posted {
            assert!(
                crate::language::chat::chat_holds(host.as_ref(), text)
                    .await
                    .unwrap_or(false),
                "the workspace holds {text:?} after the daemon started again"
            );
        }
    });
}

/// A signed program sends only its uploaded file to a Direct. Images have a pixel
/// width and height on the client, so the byte count comes from the workspace.
#[test]
fn files_without_a_caption_in_a_private_conversation() {
    use crate::language::files_support::{Session, put, unbase64};
    use tilo_actions::{ActionAddress, InvocationUpdate};

    async fn call(member: &host::Member, resource: &str, action: &str, args: &Value) -> Value {
        match member
            .call(CHAT, ActionAddress::new(resource, action), args)
            .await
        {
            Ok(InvocationUpdate::Succeeded { output, .. }) => output.value.expect("Chat's answer"),
            other => panic!("Chat {action} on {resource}: {other:?}"),
        }
    }

    // The native bridge calls the installed workspace actions without a Chat window.
    host::run(|host| async move {
        let me = host.member("Ada's phone", host.workspace()).await;
        let (grace, recipient) = host.other_person("Grace", host.workspace()).await;
        let (other, _) = host.other_person("Bo", host.workspace()).await;
        let direct = call(
            &me,
            CHAT_RESOURCE,
            "message_person",
            &json!({"who": {"person": hex::encode(recipient)}}),
        )
        .await;
        let address = |item: &Value| {
            format!(
                "{CHAT_RESOURCE}:{}",
                item["id"].as_str().expect("Chat resource")
            )
        };
        let to = address(&direct);
        let send = ActionAddress::new(&to, "send");
        for attachments in [
            json!([]),
            json!([{"name": "broken.png", "content": "tilo.content:broken"}]),
        ] {
            let rejected = me
                .call(
                    CHAT,
                    send.clone(),
                    &json!({"body": "", "attachments": attachments}),
                )
                .await;
            assert!(
                matches!(rejected, Ok(InvocationUpdate::Failed { .. })),
                "{rejected:?}"
            );
        }

        let agent = host.agent();
        let session = Session::Agent(&agent);
        let png = unbase64(
            "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=",
        );
        for (name, bytes, media) in [
            ("route.png", png.as_slice(), "image/png"),
            ("agenda.txt", b"Coffee at noon.".as_slice(), "text/plain"),
        ] {
            let content = put(&session, host.workspace(), bytes).await;
            let mut file = json!({"name": name, "content": content});
            if media == "text/plain" {
                file["size"] = json!(bytes.len());
            }
            let args = json!({"body": "", "attachments": [file]});
            let denied = other.call(CHAT, send.clone(), &args).await;
            assert!(
                matches!(denied, Ok(InvocationUpdate::Failed { .. })),
                "{denied:?}"
            );
            let sent = call(&me, &to, "send", &args).await;
            let read = call(&grace, &address(&sent), "read", &json!({})).await;
            let fields = &read["fields"];
            assert_eq!(fields["body"], "", "{read}");
            assert_eq!(fields["attachments"]["count"], 1, "{read}");
            let attached = &fields["attachments"]["items"][0]["fields"];
            assert_eq!(attached["name"], name);
            assert_eq!(attached["media"], media);
            assert_eq!(attached["size"], bytes.len());
            let hash = tilo_actions::content_hash(&content).expect("an uploaded file");
            assert_eq!(attached["blob"], format!("tilo-blob://{hash}"));
        }
        let read = call(&me, &to, "read", &json!({"field": "messages"})).await;
        assert_eq!(read["fields"]["messages"]["count"], 2, "{read}");
    });
}

/// Two distinct workspace identities create a named channel, read its visible name and both
/// members' names, and immediately send the first message and reply against the returned channel
/// address over the real daemon link.
#[test]
fn two_members_create_channel_see_visible_names_and_send_first_message() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        let workspace = host.workspace().to_owned();
        opens(host.as_ref())
            .await
            .unwrap_or_else(|status| panic!("the workspace starts Chat: {status}"));
        let ada = host.member("Ada's laptop", &workspace).await;
        let (grace, _) = host.other_person("Grace", &workspace).await;

        let owner_name = tilo_identity::provisioning::login_account_display_name();
        let seen_by_grace = grace
            .members(&workspace)
            .await
            .expect("Grace reads workspace members");
        let member_names: Vec<&str> = seen_by_grace
            .iter()
            .filter_map(|m| m.get("name").and_then(Value::as_str))
            .collect();
        assert!(
            member_names.contains(&owner_name.as_str()) && member_names.contains(&"Grace"),
            "both identities carry visible names: {seen_by_grace:?}"
        );

        let created = ada
            .call(
                "so.tilo.chat",
                tilo_actions::ActionAddress::new(CHAT_RESOURCE, "new_channel"),
                &json!({"name": "design"}),
            )
            .await;
        let channel = match created {
            Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => output
                .resources
                .into_iter()
                .next()
                .expect("new-channel returns the created channel address"),
            other => panic!("new-channel succeeded with channel address: {other:?}"),
        };

        let first = ada
            .call(
                "so.tilo.chat",
                tilo_actions::ActionAddress::new(channel.as_str(), "send"),
                &json!({"body": "Hello Grace"}),
            )
            .await;
        assert!(
            matches!(first, Ok(tilo_actions::InvocationUpdate::Succeeded { .. })),
            "immediate first send against returned channel ID succeeds: {first:?}"
        );

        let reply = grace
            .call(
                "so.tilo.chat",
                tilo_actions::ActionAddress::new(channel.as_str(), "send"),
                &json!({"body": "Hi Ada!"}),
            )
            .await;
        assert!(
            matches!(reply, Ok(tilo_actions::InvocationUpdate::Succeeded { .. })),
            "second identity replies to the same channel ID: {reply:?}"
        );

        let id = channel
            .strip_prefix("tl:so.tilo.chat:")
            .expect("Chat channel address");
        for (who, member) in [("Grace", &grace), ("Ada", &ada)] {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                let (documents, summary) = member.visible_documents(&workspace, CHAT).await;
                let named = documents
                    .iter()
                    .any(|(_, doc)| doc[format!("r:{id}")]["f"]["name"] == "design");
                let mut messages = Vec::new();
                for (_, doc) in &documents {
                    for (key, row) in doc.as_object().into_iter().flat_map(|map| map.iter()) {
                        if row["p"] == id && row["k"] == "tl.so.tilo.chat.Message" {
                            let msg_id = key.strip_prefix("r:").unwrap_or(key.as_str());
                            let inline = &row["f"]["body"];
                            let body = if inline.is_null() {
                                documents
                                    .iter()
                                    .find(|(record, _)| record.ends_with(&format!("/{msg_id}~0")))
                                    .map_or_else(
                                        || "missing-content".to_owned(),
                                        |(_, content)| content.to_string(),
                                    )
                            } else {
                                inline.to_string()
                            };
                            messages.push(body);
                        }
                    }
                }
                if named
                    && messages.len() == 2
                    && messages.iter().any(|body| body.contains("Hello Grace"))
                    && messages.iter().any(|body| body.contains("Hi Ada!"))
                {
                    break;
                }
                let records: Vec<&str> = documents.iter().map(|(r, _)| r.as_str()).collect();
                assert!(
                    std::time::Instant::now() < deadline,
                    "{who} did not see channel {id} named \"design\" with both messages within 20s: \
                     named={named}, messages={messages:?}, records={records:?}, docs_summary=({summary})"
                );
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
        }
    });
}
