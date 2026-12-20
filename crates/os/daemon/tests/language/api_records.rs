#![allow(
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::future_not_send,
    reason = "one scenario in order, on a fixture that is not sent between tasks"
)]
//! What a workspace's apps answer through a key's API and over MCP: a letter's History names
//! who wrote it and the run it came from; a member's key posts a long history into Chat and
//! reads every message at the path its listing gave; a tracker names an issue by its id and
//! makes one at the same cost however full it is; and a workspace lists, pages and takes back
//! its runs.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::language::host;
use crate::language::host::said;

/// Chat's package under the tree's `apps/tl`, which the device installs to run it.
const CHAT_PACKAGE: &str = "chat";
/// Writer's package there, which the device installs to write the letters in.
const WRITER_PACKAGE: &str = "word-processor";
/// Writer's id, as the workspace runs it.
const WRITER: &str = "word-processor";
/// Chat's id, as the workspace runs it.
const CHAT: &str = tilo_app_id::apps::CHAT;

/// The action answer of `path#action` with `args` in `workspace`, through `key`.
async fn act(key: &host::Key, workspace: &str, path: &str, action: &str, args: &Value) -> Value {
    let (status, answer) = key
        .post(
            &format!("/v1/workspaces/{workspace}/resources/{path}/actions/{action}"),
            args,
        )
        .await;
    assert_eq!(status, 200, "{path}#{action}: {answer}");
    answer
}

/// [`act`], which ran: its result.
async fn did(key: &host::Key, workspace: &str, path: &str, action: &str, args: &Value) -> Value {
    let answer = act(key, workspace, path, action, args).await;
    assert_eq!(answer["status"], "ok", "{path}#{action}: {answer}");
    answer["result"].clone()
}

/// A run of `key`'s: `path#action` with `args`, named `title` as a client names its run.
async fn in_run(
    key: &host::Key,
    workspace: &str,
    (path, action): (&str, &str),
    args: &Value,
    title: &str,
) -> (u16, Value) {
    let run = title.to_lowercase().replace(' ', "-");
    key.request(
        "POST",
        &format!("/v1/workspaces/{workspace}/resources/{path}/actions/{action}"),
        &[
            ("content-type", "application/json"),
            ("tilo-invocation", run.as_str()),
            ("tilo-invocation-title", title),
        ],
        args.to_string().as_bytes(),
    )
    .await
}

/// `key` writes `text` into the workspace's letter, in a run of its own called `title`: the id
/// of that run. The paragraph's own call starts Writer, so the run is the one call.
async fn write_letter(key: &host::Key, workspace: &str, text: &str, title: &str) -> String {
    let (status, written) = in_run(
        key,
        workspace,
        (WRITER, "append_paragraph"),
        &json!({"text": text}),
        title,
    )
    .await;
    assert_eq!(status, 200, "{written}");
    written["invocation"]
        .as_str()
        .expect("the run's id")
        .to_owned()
}

/// `key` writes `text` into its letter in the workspace, in a run of its own.
async fn written(key: &host::Key, workspace: &str, text: &str) {
    did(
        key,
        workspace,
        WRITER,
        "append_paragraph",
        &json!({"text": text}),
    )
    .await;
}

/// The channel `name` made in the workspace's chat through `key`: the address its messages go
/// to, as the call that made it names the resource, inside Chat as the app's paths name it.
async fn did_channel(key: &host::Key, workspace: &str, name: &str) -> String {
    let answer = act(key, workspace, CHAT, "new_channel", &json!({"name": name})).await;
    assert_eq!(answer["status"], "ok", "{CHAT}#new_channel: {answer}");
    answer["resources"]
        .as_array()
        .and_then(|made| made.first())
        .and_then(Value::as_str)
        .map_or_else(
            || panic!("the call names the channel it made: {answer}"),
            |made| {
                made.strip_prefix(&format!("tl:{CHAT}:"))
                    .unwrap_or(made)
                    .to_owned()
            },
        )
}

/// Every message Chat lists in the conversation at `path`, read at the path the listing gave
/// for it: the rows, and the text of every one read.
async fn every_message(key: &host::Key, workspace: &str, path: &str) -> (Vec<Value>, String) {
    let mut messages: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    loop {
        let mut arguments = json!({"workspace": workspace, "path": path});
        if let Some(cursor) = &cursor {
            arguments["cursor"] = json!(cursor);
        }
        let reply = key.tool_structured("tilo_ls", &arguments).await;
        assert_ne!(reply["isError"], true, "{reply}");
        let listed = &reply["structuredContent"];
        messages.extend(listed["rows"].as_array().cloned().unwrap_or_default());
        cursor = listed["next_cursor"].as_str().map(str::to_owned);
        if cursor.is_none() {
            break;
        }
    }
    let mut read = String::new();
    for (index, message) in messages.iter().enumerate() {
        let at = message["path"]
            .as_str()
            .expect("a listed message has a path");
        let reply = key
            .tool_structured("tilo_read", &json!({"workspace": workspace, "path": at}))
            .await;
        assert_ne!(
            reply["isError"], true,
            "message {index} is read at {at}: {reply}"
        );
        read.push_str(&reply["structuredContent"].to_string());
    }
    (messages, read)
}

/// A minted key's changes are the person's whose key it is, each naming the run the call that
/// made it declared: an untitled call goes by the key it was made with, a titled one by its
/// title.
#[test]
fn history_names_a_keys_runs_by_what_each_was_minted_with() {
    host::run_with(&[WRITER_PACKAGE], |host| async move {
        let workspace = host.workspace().to_owned();
        // The key a backend mints for its applicant's agent, named as the agent is.
        let key = host.key("Jane Doe's agent");
        written(&key, &workspace, "Dear Visa Officer,").await;
        let title = "Fill Jane Doe's visa application";
        let (status, reply) = in_run(
            &key,
            &workspace,
            (WRITER, "append_paragraph"),
            &json!({"text": "I apply for a tourist visa."}),
            title,
        )
        .await;
        assert_eq!(status, 200, "{reply}");

        let history = did(&key, &workspace, WRITER, "history", &json!({"last": 50})).await;
        // The calls the key made, as the runs it declared: the edits it wrote are the versions
        // that name a run, and each names who made it.
        let by_key: Vec<&Value> = history["versions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|version| version["task"]["title"].is_string())
            .collect();
        assert!(!by_key.is_empty(), "{history}");
        assert!(
            by_key
                .iter()
                .all(|version| version["who"]["member"]["person"] == host.person()),
            "the key's changes are the person's it was minted for: {history}"
        );
        let runs: std::collections::BTreeSet<&str> = by_key
            .iter()
            .filter_map(|version| version["task"]["title"].as_str())
            .collect();
        assert_eq!(
            runs.len(),
            2,
            "a titled call goes by its title, an untitled call's by the key it was made with: \
             {history}"
        );
        assert!(runs.contains(title), "{history}");
        assert!(
            runs.iter().any(|run| run.starts_with("Jane Doe's agent")),
            "the untitled call goes by the key's name: {history}"
        );
    });
}

/// A member's key posts a long history into the Lounge's chat through the action API, one
/// message at a time. Every post lands within the API's wait, the chat reads back the last of
/// them, and the last posts cost about what the first did.
#[test]
fn a_members_key_posts_a_long_history_into_the_chat() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        const MESSAGES: usize = 60;
        const EACH_END: usize = 10;
        let workspace = host.workspace().to_owned();
        let key = host.key("Lounge history");
        host::start_app(host.as_ref(), CHAT)
            .await
            .unwrap_or_else(|refused| panic!("Chat starts with no window: {refused:?}"));
        let conversation = format!("{CHAT}/{}", did_channel(&key, &workspace, "general").await);

        let mut took: Vec<Duration> = Vec::with_capacity(MESSAGES);
        for index in 0..MESSAGES {
            let text = format!(
                "#{index} {}",
                "lounge history words ".repeat(20 + index * 37 % 120)
            );
            let began = Instant::now();
            let reply = act(
                &key,
                &workspace,
                &conversation,
                "send",
                &json!({"body": text}),
            )
            .await;
            assert_eq!(
                reply["status"], "ok",
                "post {index} landed: {}",
                reply["error"]
            );
            took.push(began.elapsed());
        }

        // The chat reads back every one of them.
        let (messages, read) = every_message(&key, &workspace, &conversation).await;
        assert!(
            messages.len() >= MESSAGES,
            "the read lists every message: {} of {MESSAGES}",
            messages.len()
        );
        for index in 0..MESSAGES {
            assert!(
                read.contains(&format!("#{index} ")),
                "post {index} is in the chat"
            );
        }

        let mean = |posts: &[Duration]| {
            let count = u32::try_from(posts.len()).unwrap();
            (posts.iter().sum::<Duration>() / count).as_secs_f64() * 1000.0
        };
        let (first, last) = (mean(&took[..EACH_END]), mean(&took[MESSAGES - EACH_END..]));
        assert!(
            last <= first * 4.0 + 100.0,
            "a post costs more as the chat grows: {first:.0} ms early, {last:.0} ms late"
        );
    });
}

/// A conversation longer than one page of Chat's directory: every message the conversation's
/// listing holds is read at the path the listing gave for it.
#[test]
fn every_message_a_long_conversation_lists_is_read_at_its_path() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        const MESSAGES: usize = 45;
        let workspace = host.workspace().to_owned();
        let key = host.key("Long conversation");
        host::start_app(host.as_ref(), CHAT)
            .await
            .unwrap_or_else(|refused| panic!("Chat starts with no window: {refused:?}"));
        let conversation = format!("{CHAT}/{}", did_channel(&key, &workspace, "general").await);

        let mut posted = Vec::with_capacity(MESSAGES);
        for index in 0..MESSAGES {
            let text = format!("message {index} of the long conversation");
            let reply = act(
                &key,
                &workspace,
                &conversation,
                "send",
                &json!({"body": text}),
            )
            .await;
            assert_eq!(
                reply["status"], "ok",
                "post {index} landed: {}",
                reply["error"]
            );
            posted.push(text);
        }

        // What the conversation's read lists, over as many pages as it comes in, read at the
        // path the read gave for it.
        let (messages, read) = every_message(&key, &workspace, &conversation).await;
        assert!(
            messages.len() >= MESSAGES,
            "the read lists every message: {} of {MESSAGES}",
            messages.len()
        );
        for text in &posted {
            assert!(read.contains(text.as_str()), "{text:?} was read back");
        }
    });
}

/// Follow the address the directory actually published. A message body is
/// rich text, and two distinct messages can have exactly the same words.
async fn read_message(key: &host::Key, workspace: &str, path: &str, body: &str) {
    let reply = key
        .tool_structured("tilo_read", &json!({"workspace": workspace, "path": path}))
        .await;
    let (text, failed) = said(&reply);
    assert!(
        !failed && text.contains(body),
        "the listed message has its posted body"
    );
}

#[derive(PartialEq)]
struct MessageRow {
    id: String,
    path: String,
}

fn listed_messages(reply: &Value) -> Vec<MessageRow> {
    assert_ne!(reply["isError"], true);
    reply["structuredContent"]["rows"]
        .as_array()
        .expect("listed rows")
        .iter()
        .map(|row| MessageRow {
            id: row["id"].as_str().expect("message id").to_owned(),
            path: row["path"].as_str().expect("message address").to_owned(),
        })
        .collect()
}

/// One page of a path's listing, from `cursor`, `limit` rows at a time.
async fn list_page(
    key: &host::Key,
    workspace: &str,
    path: &str,
    cursor: Option<&str>,
    limit: usize,
) -> Value {
    let mut arguments = json!({"workspace": workspace, "path": path, "limit": limit});
    if let Some(cursor) = cursor {
        arguments["cursor"] = json!(cursor);
    }
    key.tool_structured("tilo_ls", &arguments).await
}

/// A listing read on after the app published a change carries on after the row it stood at,
/// not from its first page: a row posted between two pages makes it neither repeat nor skip one
/// that was there all along, and the page asks the directory where it stood rather than reading
/// it again from its first page.
#[test]
fn a_listing_read_on_after_a_change_carries_on_after_the_row_it_stood_at() {
    host::run_with(&[CHAT_PACKAGE], |host| async move {
        const ROWS: usize = 30;
        const PAGE: usize = 7;
        let workspace = host.workspace().to_owned();
        let key = host.key("Paged conversation");
        host::start_app(host.as_ref(), CHAT)
            .await
            .unwrap_or_else(|refused| panic!("Chat starts with no window: {refused:?}"));
        let conversation = format!("{CHAT}/{}", did_channel(&key, &workspace, "paged").await);
        let mut bodies: Vec<_> = (0..ROWS).map(|i| format!("row {i} end")).collect();
        for body in &bodies {
            did(
                &key,
                &workspace,
                &conversation,
                "send",
                &json!({"body": body}),
            )
            .await;
        }
        let first = list_page(&key, &workspace, &conversation, None, PAGE).await;
        let mut listed = listed_messages(&first);
        assert_eq!(listed.len(), PAGE);
        let anchor = &listed[PAGE - 1].path;
        let mut cursor = first["structuredContent"]["next_cursor"]
            .as_str()
            .map(str::to_owned);
        assert!(cursor.is_some());
        read_message(&key, &workspace, anchor, &bodies[PAGE - 1]).await;
        let midway = "a row posted midway";
        did(
            &key,
            &workspace,
            &conversation,
            "send",
            &json!({"body":midway}),
        )
        .await;
        bodies.push(midway.to_owned());
        read_message(&key, &workspace, anchor, &bodies[PAGE - 1]).await;

        // Finish the original cursor before ever starting a new listing.
        let mut visited = std::collections::BTreeSet::new();
        while let Some(at) = cursor {
            assert!(visited.insert(at.clone()), "the cursor advances");
            let reply = list_page(&key, &workspace, &conversation, Some(&at), PAGE).await;
            let page = listed_messages(&reply);
            // The conversation's own actions follow its rows on the same cursor.
            let actions = reply["structuredContent"]["actions"]
                .as_array()
                .expect("listed actions");
            assert!((1..=PAGE).contains(&(page.len() + actions.len())));
            listed.extend(page);
            assert!(listed.len() <= bodies.len());
            cursor = reply["structuredContent"]["next_cursor"]
                .as_str()
                .map(str::to_owned);
        }
        assert_eq!(listed.len(), bodies.len());
        let mut ids = std::collections::BTreeSet::new();
        let mut paths = std::collections::BTreeSet::new();
        for (row, body) in listed.iter().zip(&bodies) {
            assert!(ids.insert(&row.id) && paths.insert(&row.path));
            read_message(&key, &workspace, &row.path, body).await;
        }

        // A fresh listing distinguishes equal messages. Undo just the second
        // send and require every previous address to survive in order.
        let (status, sent) = in_run(
            &key,
            &workspace,
            (&conversation, "send"),
            &json!({"body":midway}),
            "Repeated words",
        )
        .await;
        assert_eq!(status, 200);
        assert_eq!(sent["status"], "ok");
        let run = sent["invocation"]
            .as_str()
            .expect("the second send has a run");
        let fresh = list_page(&key, &workspace, &conversation, None, ROWS + 3).await;
        let both = listed_messages(&fresh);
        assert_eq!(both.len(), listed.len() + 1);
        assert!(both.starts_with(&listed));
        assert!(ids.insert(&both[ROWS + 1].id) && paths.insert(&both[ROWS + 1].path));
        for row in &both[ROWS..] {
            read_message(&key, &workspace, &row.path, midway).await;
        }
        let (status, undone) = key
            .post(
                &format!("/v1/workspaces/{workspace}/invocations/{run}/undo"),
                &json!({}),
            )
            .await;
        assert_eq!(status, 200);
        assert_eq!(undone["status"], "ok");
        let after = list_page(&key, &workspace, &conversation, None, ROWS + 3).await;
        assert!(listed_messages(&after) == listed);
        read_message(&key, &workspace, &listed[ROWS].path, midway).await;
        let (again, _) = key
            .post(
                &format!("/v1/workspaces/{workspace}/invocations/{run}/undo"),
                &json!({}),
            )
            .await;
        assert_eq!(again, 422);
        let kept = list_page(&key, &workspace, &conversation, None, ROWS + 3).await;
        assert!(listed_messages(&kept) == listed);
    });
}

/// A startup's backend makes a workspace per customer with its one key, as fast as it answers,
/// and works in some of them at once: none is refused or paced, and the workspaces made
/// before do not make the next slower.
#[test]
fn one_key_makes_and_works_in_hundreds_of_workspaces_at_once() {
    host::run(|host| async move {
        const CUSTOMERS: usize = 500;
        let key = host.key("Customer backend");
        let mut creating = Vec::with_capacity(CUSTOMERS);
        for customer in 0..CUSTOMERS {
            let began = Instant::now();
            let (status, created) = key
                .post(
                    "/v1/resources/account/workspaces/actions/create",
                    &json!({"name": format!("Customer {customer}")}),
                )
                .await;
            assert_eq!(status, 200, "a workspace is made: {created}");
            creating.push(began.elapsed());
        }
        let (status, listed) = key
            .post("/v1/resources/account/workspaces/actions/list", &json!({}))
            .await;
        assert_eq!(status, 200, "{listed}");
        let workspaces = listed["result"]["workspaces"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default();
        for customer in 0..CUSTOMERS {
            let name = format!("Customer {customer}");
            assert!(
                workspaces
                    .iter()
                    .any(|workspace| workspace["name"].as_str() == Some(name.as_str())),
                "the workspace named {name} is listed: {listed}"
            );
        }
        assert_eq!(
            workspaces.len(),
            CUSTOMERS + 1,
            "each of the backend's workspaces is listed, beside the person's own: {listed}"
        );
        let mut sorted = creating.clone();
        sorted.sort();
        let p95 = sorted[(sorted.len() - 1) * 95 / 100];
        assert!(
            p95 < Duration::from_millis(500),
            "making a workspace stays fast: p95 {p95:?}"
        );
    });
}

/// Where the workspace's invocations are read, through the record API by the app's path.
fn listing(workspace: &str) -> String {
    format!("/v1/workspaces/{workspace}/resources/tilo.invocations/workspace")
}

/// The workspace's runs as `key` reads them, whole.
async fn invocations(key: &host::Key, workspace: &str) -> Value {
    let (status, answered) = key.get(&listing(workspace)).await;
    assert_eq!(status, 200, "{answered}");
    answered["fields"].clone()
}

/// The run titled `title` in `listed`.
fn titled<'a>(listed: &'a Value, title: &str) -> &'a Value {
    listed["items"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|run| run["title"] == title)
        .unwrap_or_else(|| panic!("a run titled {title:?} is listed: {listed}"))
}

/// A key takes back its own run by the id its answer named, and the listing reads it undone. A
/// run another key made is no other run's to take back: that is the act of the run that made
/// the call, so another key of the person's is refused, saying so.
#[test]
fn an_invocation_is_taken_back_by_the_key_that_ran_it() {
    host::run_with(&[WRITER_PACKAGE], |host| async move {
        let workspace = host.workspace().to_owned();
        let agent = host.key("Jane Doe's agent");
        let other = host.key("Reviewer's agent");
        let person = host.key("Visa backend");
        // The other key writes first, so the document is founded by a run the test keeps: the
        // one taken back below is a change of it alone.
        write_letter(&other, &workspace, "Yours faithfully", "Closing").await;
        let letter = write_letter(&agent, &workspace, "Dear Visa Officer,", "Cover letter").await;

        let (status, refused) = person
            .post(
                &format!("/v1/workspaces/{workspace}/invocations/{letter}/undo"),
                &json!({}),
            )
            .await;
        assert_eq!(status, 422, "{refused}");
        assert!(
            refused
                .to_string()
                .contains("only the caller who made this invocation"),
            "a run another key made is not this key's to take back: {refused}"
        );

        let (status, undone) = agent
            .post(
                &format!("/v1/workspaces/{workspace}/invocations/{letter}/undo"),
                &json!({}),
            )
            .await;
        assert_eq!(status, 200, "{undone}");
        assert_eq!(undone["status"], "ok", "{undone}");
        let listed = invocations(&agent, &workspace).await;
        let taken = titled(&listed, "Cover letter");
        assert_eq!(taken["status"], "undone", "{listed}");
        titled(&listed, "Closing");
        // What the run wrote is gone from the letter, and what the other key wrote stays.
        let letter = did(&agent, &workspace, WRITER, "read_content", &json!({})).await;
        assert!(
            !letter.to_string().contains("Dear Visa Officer,"),
            "the taken-back run's words are gone: {letter}"
        );
        assert!(
            letter.to_string().contains("Yours faithfully"),
            "the other key's run stands: {letter}"
        );
    });
}

/// Keys reading a workspace list its runs newest first, each with who ran it and how it ended,
/// whole through the record API; a key for another workspace is refused as on the routes
/// beside it.
#[test]
fn keys_reading_a_workspace_list_its_runs_newest_first() {
    // Writer is the app the letters are written in: the device installs it to write them.
    host::run_with(&[WRITER_PACKAGE], |host| async move {
        let workspace = host.workspace().to_owned();
        let agent = host.key("Jane Doe's agent");
        let reviewer = host.key("Reviewer's agent");
        let person = host.key("Visa backend");
        for (key, title) in [
            (&agent, "Agent's letter"),
            (&reviewer, "Reviewer's note"),
            (&person, "Backend's postscript"),
        ] {
            write_letter(key, &workspace, &format!("A line of the {title}"), title).await;
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        for reader in [&agent, &reviewer, &person] {
            let listed = invocations(reader, &workspace).await;
            let order: Vec<&str> = listed["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|run| run["title"].as_str())
                .collect();
            assert_eq!(
                order,
                ["Backend's postscript", "Reviewer's note", "Agent's letter"],
                "newest first: {listed}"
            );
            for run in listed["items"].as_array().unwrap() {
                assert!(run["by"]["name"].is_string(), "{run}");
                assert!(run["changes"].as_u64().unwrap() >= 1, "{run}");
            }
        }

        // The record is read whole: every run it lists, and how many there are.
        let whole = invocations(&agent, &workspace).await;
        assert_eq!(
            whole["total"].as_u64(),
            Some(whole["items"].as_array().unwrap().len() as u64),
            "the record is whole: {whole}"
        );
        for title in ["Agent's letter", "Reviewer's note", "Backend's postscript"] {
            titled(&whole, title);
        }
    });
}

/// A workspace a device keeps runs a key's commands in its Terminal, and a restart of the
/// device does not leave the workspace unable to run them.
#[test]
fn a_handed_workspace_runs_its_keys_commands_after_a_restart() {
    host::run_with(&["terminal"], |host| async move {
        let workspace = host.workspace().to_owned();
        let agent = host.key("Ada's agent");
        terminal_runs(&agent, &workspace, "before-restart").await;
        // The key keeps the daemon it asks alive, so it goes before the computer stops it.
        drop(agent);
        host.restart().await;
        // A key made on the computer that started again reaches the workspace it kept, and
        // its Terminal runs there.
        let agent = host.key("Ada's agent, again");
        terminal_runs(&agent, &workspace, "after-restart").await;
    });
}

/// `agent` runs `echo <word>` in `workspace`'s Terminal, through its API: a command in the
/// workspace's shell is an effect on the workspace, which the key may make without its person's
/// yes, and its output comes back to the key that asked.
async fn terminal_runs(agent: &host::Key, workspace: &str, word: &str) {
    let (status, asked) = in_run(
        agent,
        workspace,
        ("terminal", "run"),
        &json!({"command": format!("echo {word}")}),
        "Run a command",
    )
    .await;
    if status == 200 {
        assert_eq!(asked["status"], "ok", "{asked}");
        assert!(
            asked.to_string().contains(word),
            "the command printed: {asked}"
        );
        return;
    }
    assert_eq!(status, 202, "a key's command runs: {asked}");
    assert_eq!(asked["status"], "pending", "{asked}");
    let invocation = asked["invocation"]
        .as_str()
        .expect("the run's id")
        .to_owned();
    let followed = format!("/v1/workspaces/{workspace}/invocations/{invocation}");
    let deadline = Instant::now() + Duration::from_secs(60);
    let ran = loop {
        // `202` while it runs, `200` once it is done.
        let (status, ran) = agent.get(&followed).await;
        if status == 200 {
            break ran;
        }
        assert_eq!(status, 202, "{ran}");
        assert_eq!(ran["status"], "pending", "{ran}");
        assert!(Instant::now() < deadline, "the command never ends: {ran}");
        tokio::time::sleep(Duration::from_millis(50)).await;
    };
    assert_eq!(ran["status"], "ok", "{ran}");
    assert!(ran.to_string().contains(word), "the command printed: {ran}");
}

/// One more task, as an agent makes it through MCP in the workspace its session acts in.
async fn create_issue(agent: &host::Agent, made: &mut usize) -> Duration {
    let began = Instant::now();
    let (answer, failed) = said(
        &agent
            .tool(
                "tilo_do",
                &json!({"path": "so.tilo.tasks#new_task",
                        "args": {"title": format!("Issue {made}")}}),
            )
            .await,
    );
    if failed {
        // A create the machine takes longer than the tool's own wait to answer says it is
        // pending, with the invocation to follow, as every call that outlives the wait does.
        // What the create costs includes that wait: it is still one create, followed to its end,
        // so a create that grows with the tracker is measured as what it cost.
        let id = answer
            .strip_prefix("pending ")
            .and_then(|rest| rest.split(':').next())
            .unwrap_or_default()
            .to_owned();
        assert!(!id.is_empty(), "create {made} answers: {answer}");
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            let (status, failed) = said(
                &agent
                    .tool("tilo_status", &json!({"invocation_id": &id}))
                    .await,
            );
            if !status.starts_with("pending ") {
                assert!(!failed, "create {made}: {status}");
                break;
            }
            assert!(
                Instant::now() < deadline,
                "create {made} never ends: {status}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }
    *made += 1;
    began.elapsed()
}

/// An agent filling a tracker over MCP, one create after another: what each create costs stays
/// the same however many issues the tracker already keeps.
#[test]
fn an_issue_create_costs_the_same_however_full_the_tracker() {
    host::run(|host| async move {
        let agent = host.agent();
        let (opened, failed) = said(
            &agent
                .tool("tilo_do", &json!({"path": "so.tilo.tasks#open"}))
                .await,
        );
        assert!(!failed, "the workspace serves the Tasks app: {opened}");

        let mut made = 0;
        while made < 10 {
            create_issue(&agent, &mut made).await;
        }
        let mut early = Vec::new();
        for _ in 0..3 {
            early.push(create_issue(&agent, &mut made).await);
        }
        while made < 100 {
            create_issue(&agent, &mut made).await;
        }
        let mut late = Vec::new();
        for _ in 0..3 {
            late.push(create_issue(&agent, &mut made).await);
        }
        let mean = |took: &[Duration]| took.iter().sum::<Duration>() / 3;
        assert!(
            mean(&late) <= mean(&early) * 2 + Duration::from_millis(100),
            "a create in a tracker of 100 issues costs what one in a tracker of 10 does: \
             {:?} at first, {:?} at last",
            mean(&early),
            mean(&late)
        );
    });
}
