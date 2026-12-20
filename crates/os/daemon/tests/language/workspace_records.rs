//! The records a workspace keeps for its apps, reached the way a person, an agent and another
//! device reach them on the daemon that keeps the workspace: the device's own MCP session, a key
//! over `/v1`, and a guest admitted by invitation over the device link. A create answers the
//! record it made and it reads back; the first write into a chain the workspace keeps no part of
//! is taken; content goes in and the workspace keeps it; what a role refuses is answered
//! refused, saying why; and what an app keeps for the whole workspace is offered once the
//! workspace keeps it.

use serde_json::{Value, json};
use tilo_actions::InvocationUpdate;
use tilo_actions::remote::ActionCallError;

use crate::language::guests::guest;
use crate::language::host;
use crate::language::host::said;

/// `name` of a tool's answer: typed, or in the JSON its text carries.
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

/// Discussion's package id: the system's comments on any resource of the workspace.
const DISCUSSION: &str = "so.tilo.lang.discussion";

/// One stdio client owns the person's directory walk for the whole conversation.
struct PersonMcp {
    child: std::process::Child,
    answers: std::sync::mpsc::Receiver<Value>,
    id: u64,
}

impl PersonMcp {
    fn open(profile: &std::path::Path) -> Self {
        use std::io::{BufRead as _, BufReader};
        use std::process::Stdio;
        use tilo_test_env::SpawnUnderEnvLock as _;

        let cli = tilo_test_env::sibling_binary("tilo-cli", "tilo");
        let mut child = std::process::Command::new(cli)
            .env(tilo_machine::DAEMON_PROFILE_VAR, profile)
            .args(["mcp", "--as-me"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn_locked()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let (send, answers) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in output.lines() {
                let answer = serde_json::from_str(&line.unwrap()).unwrap();
                if send.send(answer).is_err() {
                    break;
                }
            }
        });
        let mut client = Self {
            child,
            answers,
            id: 0,
        };
        let init = client.request("initialize", &json!({}));
        assert_eq!(init["serverInfo"]["name"], "tilo");
        client
    }

    fn request(&mut self, method: &str, params: &Value) -> Value {
        use std::io::Write as _;
        self.id += 1;
        let request = json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params});
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        let answer = tilo_test_env::recv(method, &self.answers);
        assert_eq!(answer["id"], self.id);
        assert!(
            answer.get("error").is_none(),
            "{method} failed: {}",
            answer["error"]["data"]["reason"]
        );
        answer["result"].clone()
    }

    fn tool(&mut self, name: &str, arguments: &Value) -> Value {
        let reply = self.request("tools/call", &json!({"name":name,"arguments":arguments}));
        let answer = &reply["structuredContent"];
        assert_eq!(
            reply["isError"], false,
            "{name}: {}",
            answer["error"]["code"]
        );
        answer.clone()
    }

    fn new_note(&mut self, args: &Value) -> Value {
        let made = self.tool(
            "tilo_do",
            &json!({"path":"so.tilo.notes#new_note","args":args}),
        );
        assert_eq!(made["status"], "ok");
        made["result"].clone()
    }
}

impl Drop for PersonMcp {
    fn drop(&mut self) {
        drop(self.child.stdin.take());
        if std::thread::panicking() {
            let _ = self.child.kill();
        }
        let _ = self.child.wait();
    }
}

/// The first note puts a notebook alongside the package, both labelled Notes.
/// Ask the advertised action before any lookup by the notebook's stable key.
#[test]
fn the_person_can_call_the_notebook_read_just_listed() {
    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let _running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let mut client = PersonMcp::open(profile);
        let list = json!({"path":"so.tilo.notes","kind":"resources","limit":100});
        let initial = client.tool("tilo_ls", &list);
        assert_eq!(initial["rows"].as_array().unwrap().len(), 1);
        assert_eq!(initial["rows"][0]["name"], "Notes");
        assert_eq!(initial["rows"][0]["id"], "tl:so.tilo.notes");
        assert_eq!(initial["rows"][0]["reads"], false);

        let parent = client.new_note(&json!({"title":"Seed library"}));
        let child = client.new_note(&json!({"title":"West table","parent":parent}));
        let leaf = child["id"].as_str().unwrap().rsplit('/').next().unwrap();
        let saved = client.tool(
            "tilo_read",
            &json!({"path":format!("so.tilo.notes/{leaf}")}),
        );
        assert_eq!(saved["fields"]["id"], child["id"]);
        assert_eq!(saved["fields"]["fields"]["title"], "West table");
        let before = client.tool("tilo_ls", &list);
        let note = client.new_note(&json!({"title":"Count packets","body":"Three trays"}));
        let after = client.tool("tilo_ls", &list);
        let rows = after["rows"].as_array().unwrap();
        let root = rows.iter().find(|row| row["name"] == "Notes").unwrap();
        assert_eq!(root["reads"], true);
        assert!(root["kind"].as_str().unwrap().ends_with("Notebook"));
        let package = rows.iter().find(|row| row["name"] == "Notes 2").unwrap();
        assert_eq!(package["id"], "tl:so.tilo.notes");
        assert_eq!(package["reads"], false);
        assert_ne!(root["key"], package["key"]);
        assert!(
            before["rows"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == "Notes" && r["key"] == root["key"])
        );

        let path = "so.tilo.notes/Notes#read";
        let offered = client.tool(
            "tilo_ls",
            &json!({"path":path,"kind":"actions","limit":100}),
        );
        let [read] = offered["actions"].as_array().unwrap().as_slice() else {
            panic!("one declared action");
        };
        assert_eq!(read["id"], "read");
        assert_eq!(read["kind"], "read");
        let params = read["params"].as_array().unwrap();
        assert_eq!(params.len(), 5);
        for name in ["version", "field", "where", "after", "limit"] {
            assert!(
                params
                    .iter()
                    .any(|p| p["name"] == name && p["required"] == false)
            );
        }

        let key = root["key"]
            .as_str()
            .unwrap()
            .strip_prefix("tl:so.tilo.notes:")
            .unwrap();
        let keyed = format!("so.tilo.notes/{key}#read");
        let mut query = |path: &str, title: &str, limit: u64| {
            let args = json!({"field":"notes","where":{"title":title},"limit":limit});
            let answer = client.tool("tilo_do", &json!({"path":path,"args":args}));
            assert_eq!(answer["status"], "ok");
            answer["result"]["fields"]["notes"].clone()
        };
        for (address, limit) in [(path, 100), (keyed.as_str(), 10), (path, 100)] {
            let page = query(address, "Count packets", limit);
            assert_eq!(page["count"], 1);
            assert_eq!(page["items"].as_array().unwrap().len(), 1);
            assert_eq!(page["items"][0]["id"], note["id"]);
            assert_eq!(page["items"][0]["fields"]["title"], "Count packets");
            assert_eq!(page["items"][0]["fields"]["body"], "Three trays");
        }
        let empty = query(path, "No such packet", 100);
        assert_eq!(empty["count"], 0);
        assert_eq!(empty["items"], json!([]));
    });
}

/// A tracker's create, answered by the device's own agent, answers the issue it made, and it
/// reads back there; a second create answers its own.
#[test]
fn a_create_answers_the_issue_it_made_and_the_issue_reads_back() {
    host::run(|host| async move {
        let agent = host.agent();
        let mut made = Vec::new();
        for title in ["Plan the launch", "Ship it"] {
            let (answer, is_error) = said(
                &agent
                    .tool(
                        "tilo_do",
                        &json!({"path": "so.tilo.tasks#new_task", "args": {"title": title}}),
                    )
                    .await,
            );
            assert!(!is_error, "the create is made: {answer}");
            // The create answers the issue it made, by the path its answer names: the task is
            // read where it stands, and it says the title it was made with.
            let issue = answer
                .lines()
                .find_map(|line| line.strip_prefix("-> "))
                .unwrap_or_else(|| panic!("the answer names it: {answer}"));
            let (task, is_error) = said(&agent.tool("tilo_read", &json!({"path": issue})).await);
            assert!(!is_error, "the issue reads where it was made: {task}");
            assert!(task.contains(title), "it reads back: {task}");
            made.push(answer);
        }
        assert_ne!(
            made[0], made[1],
            "each create answers the issue it made: {made:?}"
        );
    });
}

/// The first write into a chain the workspace keeps no part of is taken: a tracker that keeps no
/// issue yet takes its first.
#[test]
fn the_first_write_into_an_empty_chain_is_taken() {
    host::run(|host| async move {
        let agent = host.agent();
        let (filed, is_error) = said(
            &agent
                .tool(
                    "tilo_do",
                    &json!({"path": "so.tilo.tasks#new_task", "args": {"title": "Ship the launch"}}),
                )
                .await,
        );
        assert!(
            !is_error,
            "the first issue of a tracker that keeps none is filed: {filed}"
        );
    });
}

/// A member's first write founds the part of the chain the workspace keeps none of: a guest the
/// owner admitted as an editor writes the first issue, and it is taken.
#[test]
fn a_members_first_write_founds_a_chain_the_workspace_keeps_no_part_of() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let owner_device = host.member("its owner's computer", &workspace).await;
        let editor = guest(&host, &owner_device, "editor", "Grace").await;
        installs(&owner_device, &workspace, "so.tilo.tasks").await;
        let tasks = "so.tilo.tasks".to_owned();
        let listed = editor.listed(&tasks).await;
        let new_task = listed
            .iter()
            .find(|action| action.address.action == "new_task")
            .unwrap_or_else(|| panic!("Tasks offers an editor new_task: {listed:?}"));
        let then = editor
            .call(
                &tasks,
                new_task.address.clone(),
                &json!({"title": "The first issue"}),
            )
            .await
            .expect("the workspace answers the member");
        let InvocationUpdate::Succeeded { output, .. } = &then else {
            panic!("the first write founds the chain: {then:?}");
        };
        assert!(
            output
                .value
                .as_ref()
                .and_then(|value| value.get("made"))
                .and_then(Value::as_array)
                .is_some_and(|made| made.len() == 1),
            "the create answers the issue it made: {output:?}"
        );
    });
}

/// A write naming the oldest of many issues lands within a bound after the daemon restarts: the
/// tracker's issues fill more than one part of their chain, and the daemon asks for every part of
/// it as soon as it opens the tracker, so none is waited for.
#[test]
fn a_write_under_the_oldest_of_many_issues_lands() {
    host::run(|host| async move {
        let bound = std::time::Duration::from_secs(15);
        let mut oldest = Value::Null;
        {
            let agent = host.agent();
            for first in (0..2200).step_by(200) {
                let titles: Vec<Value> = (first..first + 200)
                    .map(|at| json!(format!("Issue {at}")))
                    .collect();
                let answer = agent
                    .tool_structured(
                        "tilo_do",
                        &json!({"path": "so.tilo.tasks#new_tasks", "args": {"titles": titles}}),
                    )
                    .await;
                let (text, is_error) = said(&answer);
                assert!(!is_error, "the workspace takes new_tasks: {text}");
                let made = field(&answer, "resources");
                assert_eq!(
                    made.as_array().map(Vec::len),
                    Some(200),
                    "a create answers what it made: {text}"
                );
                if oldest.is_null() {
                    // The task as the tools take it: the path its answer names it under.
                    oldest = json!(
                        made[0]
                            .as_str()
                            .and_then(|task| task.strip_prefix("tl:so.tilo.tasks:"))
                            .map_or_else(
                                || panic!("a task the workspace keeps: {}", made[0]),
                                |id| format!("so.tilo.tasks/{id}"),
                            )
                    );
                }
            }
        }
        // The daemon restarts on the same home: its agents keep nothing of what they were sent.
        host.restart().await;
        let agent = host.agent();
        let started = std::time::Instant::now();
        loop {
            let (answer, is_error) = said(
                &agent
                    .tool(
                        "tilo_do",
                        &json!({
                            "path": format!(
                                "so.tilo.tasks/{}#add_subtask",
                                oldest.as_str().unwrap_or_default()
                            ),
                            "args": {"title": "Under the oldest"},
                        }),
                    )
                    .await,
            );
            if !is_error {
                assert!(
                    started.elapsed() < bound,
                    "the write landed within the bound"
                );
                break;
            }
            assert!(
                started.elapsed() < bound,
                "a write under the oldest issue did not land within {bound:?} of the restart: \
                 {answer}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
    });
}

/// Putting content into a workspace is not the workspace's thread's work: a member's content
/// steps answer in order, and the workspace keeps what they put.
#[test]
fn a_members_content_steps_answer_and_the_workspace_keeps_what_they_put() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let key = host.key("Visa backend");
        let begun = key
            .tool(
                "tilo_put_begin",
                &json!({"workspace": workspace, "size": 10}),
            )
            .await;
        let (begun_said, is_error) = said(&begun);
        assert!(!is_error, "an upload begins: {begun_said}");
        let upload = field(&begun, "upload");
        assert!(upload.is_u64(), "an upload is named: {begun_said}");
        let (appended, is_error) = said(
            &key.tool(
                "tilo_put_append",
                &json!({"workspace": workspace, "upload": upload.clone(), "offset": 0,
                        "chunk": "Zmlyc3QgZmlsZQ=="}),
            )
            .await,
        );
        assert!(!is_error, "the step is answered: {appended}");
        let finished = key
            .tool(
                "tilo_put_finish",
                &json!({"workspace": workspace, "upload": upload}),
            )
            .await;
        let (finish_said, is_error) = said(&finished);
        assert!(!is_error, "the upload finishes: {finish_said}");
        let content = field(&finished, "content");
        let reference = content
            .as_str()
            .unwrap_or_else(|| panic!("the upload answers its content: {finish_said}"))
            .to_owned();
        assert!(
            reference.starts_with("tilo.content:"),
            "the put answers a content reference: {finish_said}"
        );
        let hash = reference.trim_start_matches("tilo.content:").to_owned();
        let (kept, is_error) = said(
            &key.tool(
                "tilo_put_have",
                &json!({"workspace": workspace, "hashes": [hash]}),
            )
            .await,
        );
        assert!(!is_error, "{kept}");
        assert!(kept.contains("true"), "the workspace keeps it: {kept}");
    });
}

/// `device` installs `app` in `workspace`, as a person installing it does: the workspace runs a
/// version of it, and the app's record has its root from then on.
async fn installs(device: &host::Member, workspace: &str, app: &str) {
    let installed = device
        .call(
            tilo_actions::remote::WORKSPACE_GOVERNANCE_PROVIDER,
            tilo_actions::remote::workspace_governance_address(workspace, "install-app"),
            &json!({
                "app": app,
                "version": "0.1.0",
                "surface": "00".repeat(32),
                "package": "00".repeat(32),
                "publisher": "00".repeat(32),
                "dev": true,
            }),
        )
        .await;
    assert!(
        matches!(installed, Ok(InvocationUpdate::Succeeded { .. })),
        "the workspace runs {app}: {installed:?}"
    );
}

/// A commenter comments and a moderator makes a channel, by the role the workspace's governance
/// names for them; the owner files the issue the comment is on, and the comment is Discussion's,
/// made from that issue.
#[test]
fn a_commenter_comments_and_a_moderator_makes_a_channel() {
    host::run_with(&["tasks"], |host| async move {
        let workspace = host.workspace().to_owned();
        let owner_device = host.member("its owner's computer", &workspace).await;
        let owner = host.agent();
        let filed = owner
            .tool_structured(
                "tilo_do",
                &json!({"path": "so.tilo.tasks#new_task", "args": {"title": "Ship the launch"}}),
            )
            .await;
        let (words, is_error) = said(&filed);
        assert!(!is_error, "{words}");
        let issue = field(&filed, "made")
            .as_array()
            .and_then(|made| made[0]["id"].as_str().map(str::to_owned))
            .unwrap_or_else(|| panic!("the issue is answered: {words}"));

        // A commenter's comment on it, through the device link as the guest their person is: a
        // comment on a task is the system's discussion, not Tasks' own, so it is Discussion's
        // `comment`, made from the task it is about. The owner's device installs Discussion in
        // the workspace, which makes its root, so its record offers `comment` on its whole with
        // no window of it open anywhere: the record's provider is what the commenter reaches.
        installs(&owner_device, &workspace, DISCUSSION).await;
        let commenter = guest(&host, &owner_device, "commenter", "Cyd").await;
        let discussion = DISCUSSION.to_owned();
        let listed = commenter.listed(&discussion).await;
        let says = listed
            .iter()
            .find(|action| action.address.action == "comment")
            .unwrap_or_else(|| panic!("Discussion's record offers comment: {listed:?}"));
        let about = tilo_actions::params::MadeFrom {
            resource: issue,
            kind: "tl.so.tilo.tasks.Task".to_owned(),
        };
        let comment = commenter
            .call(
                &discussion,
                says.address.clone(),
                &json!({
                    "text": "Looks good",
                    (tilo_actions::params::FROM_ARGUMENT): about.to_json(),
                }),
            )
            .await
            .expect("a commenter's comment answers");
        assert!(
            matches!(comment, InvocationUpdate::Succeeded { .. }),
            "a commenter's comment is saved: {comment:?}"
        );

        // A moderator's new channel in Chat: `new_channel`, where Chat's record offers it on the
        // workspace's conversations, which installing Chat made.
        installs(&owner_device, &workspace, "so.tilo.chat").await;
        let moderator = guest(&host, &owner_device, "moderator", "Mo").await;
        let chat = "so.tilo.chat".to_owned();
        let listed = moderator.listed(&chat).await;
        let new_channel = listed
            .iter()
            .find(|action| action.address.action == "new_channel")
            .unwrap_or_else(|| panic!("Chat's record offers a moderator new_channel: {listed:?}"));
        let made = moderator
            .call(
                &chat,
                new_channel.address.clone(),
                &json!({"name": "launch"}),
            )
            .await
            .expect("a moderator's new channel answers");
        assert!(
            matches!(made, InvocationUpdate::Succeeded { .. }),
            "a moderator's new channel is saved: {made:?}"
        );
    });
}

/// A carrier names no edit its caller is then refused: Chat's listings name a new channel to an
/// editor and not to a viewer, and a viewer's call naming one anyway is refused.
#[test]
fn a_carrier_names_no_edit_its_caller_is_then_refused() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let owner_device = host.member("its owner's computer", &workspace).await;
        installs(&owner_device, &workspace, "so.tilo.chat").await;
        let chat = "so.tilo.chat".to_owned();
        let new_channel = |listing: &[tilo_actions::ActionDescriptor]| {
            listing
                .iter()
                .find(|offered| offered.address.action == "new_channel")
                .map(|offered| offered.address.clone())
        };

        // A new channel is an editor's: their listing names it, and their call is taken.
        let editor = guest(&host, &owner_device, "editor", "Ed").await;
        let at = new_channel(&editor.listed(&chat).await).expect("an editor is offered a channel");
        let made = editor
            .call(&chat, at.clone(), &json!({"name": "launch"}))
            .await;
        assert!(
            matches!(made, Ok(InvocationUpdate::Succeeded { .. })),
            "an editor's new channel is saved: {made:?}"
        );

        // A viewer's call naming one is refused, and a viewer's listing names none.
        let viewer = guest(&host, &owner_device, "viewer", "Vi").await;
        let refused = viewer.call(&chat, at, &json!({"name": "lurking"})).await;
        assert!(
            matches!(refused, Ok(InvocationUpdate::Failed { .. }))
                || matches!(
                    refused,
                    Err(ActionCallError::NotPermitted | ActionCallError::Refused { .. })
                ),
            "a viewer makes no channel: {refused:?}"
        );
        assert_eq!(
            new_channel(&viewer.listed(&chat).await),
            None,
            "a viewer is offered no new channel"
        );
    });
}

/// What Chat keeps for the whole workspace is offered once the workspace keeps it.
#[test]
fn chats_document_offers_what_chat_keeps_for_the_workspace_once_told() {
    host::run(|host| async move {
        let agent = host.agent();
        let (opened, is_error) = said(
            &agent
                .tool("tilo_do", &json!({"path": "chat#open", "args": {}}))
                .await,
        );
        assert!(!is_error, "Chat opens on the workspace: {opened}");
        let (listed, is_error) = said(&agent.tool("tilo_ls", &json!({"path": "chat"})).await);
        assert!(!is_error, "{listed}");
        for kept in ["emoji", "agents"] {
            assert!(
                listed.contains(kept),
                "Chat offers what it keeps for the workspace (`{kept}`): {listed}"
            );
        }
    });
}

/// A sealed record is acted on for its owner and no one else: the owner's agent opens a Writer
/// record and acts on it, and a guest the owner admitted as an editor sees the change through
/// their own device and makes their own edit as theirs.
#[test]
fn a_sealed_record_is_acted_on_for_its_owner_and_no_one_else() {
    host::run_with(&["word-processor"], |host| async move {
        let workspace = host.workspace().to_owned();
        let owner_device = host.member("its owner's computer", &workspace).await;
        let owner = host.agent();
        let (opened, is_error) = said(
            &owner
                .tool(
                    "tilo_do",
                    &json!({"path": "word-processor#open", "args": {}}),
                )
                .await,
        );
        assert!(!is_error, "the owner opens a Writer record: {opened}");
        let (made, is_error) = said(
            &owner
                .tool(
                    "tilo_do",
                    &json!({"path": "word-processor#append_paragraph", "args": {"text": "Through the host"}}),
                )
                .await,
        );
        assert!(!is_error, "the owner's paragraph is made: {made}");

        // The record, by the path Writer publishes it at in the workspace.
        let page = host::listed(&host, "so.tilo.word-processor")
            .await
            .expect("the workspace lists Writer");
        let append = page
            .rows
            .iter()
            .filter_map(|row| row.action.as_ref())
            .find(|action| action.address.action == "append_paragraph")
            .unwrap_or_else(|| panic!("Writer's record offers a paragraph: {:?}", page.rows))
            .address
            .clone();
        let editor = guest(&host, &owner_device, "editor", "Bo").await;
        let seen = editor
            .call(
                "so.tilo.word-processor",
                append,
                &json!({"text": "By the member"}),
            )
            .await
            .expect("an editor's edit answers");
        assert!(
            matches!(seen, InvocationUpdate::Succeeded { .. }),
            "an editor's edit runs: {seen:?}"
        );
        let (read, is_error) = said(
            &owner
                .tool("tilo_read", &json!({"path": "word-processor"}))
                .await,
        );
        assert!(!is_error, "{read}");
        for name in ["Through the host", "By the member"] {
            assert!(read.contains(name), "the document reads back: {read}");
        }
    });
}

/// A watch of the whole workspace on the person's dispatch is woken by a task a call made, and
/// the workspace's feed then tells of it, named by the app it is a record of: what `tilo watch`
/// and the SDKs' watches read.
#[test]
fn a_watch_of_the_workspace_is_woken_and_told_of_a_task_a_call_made() {
    host::run(|host| async move {
        let (dispatch, caller) = (host.dispatch(), host.caller());
        let feed = dispatch
            .change_feed()
            .expect("the daemon keeps its workspace's changes");
        let from = feed
            .since(&caller, None)
            .await
            .expect("the feed answers")
            .expect("the person reads their workspace's changes");
        let woken = dispatch
            .changed(&caller, tilo_actions::remote::WatchScope::Records)
            .expect("a watch of the workspace's records is woken by its writes");
        let title = "Told to the watch";
        let (answer, is_error) = said(
            &host
                .agent()
                .tool(
                    "tilo_do",
                    &json!({"path": "so.tilo.tasks#new_task", "args": {"title": title}}),
                )
                .await,
        );
        assert!(!is_error, "the task is made: {answer}");
        tilo_test_env::within("the watch is woken by the task", woken)
            .await
            .expect("the wake answers")
            .expect("the watch is woken");
        let deadline = tilo_test_env::hang_deadline();
        loop {
            let page = feed
                .since(&caller, Some(&from.cursor))
                .await
                .expect("the feed answers")
                .expect("the person reads their workspace's changes");
            if page
                .changes
                .iter()
                .any(|change| change.app == "so.tilo.tasks")
            {
                break;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the feed tells of the task: {page:?}"
            );
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
    });
}

#[test]
fn a_notebook_continues_through_its_actions() {
    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let _running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let mut client = PersonMcp::open(profile);
        for n in 0..17 {
            client.new_note(&json!({"title":format!("Parcel {n}")}));
        }
        let path = "so.tilo.notes/Notes";
        let whole = client.tool("tilo_ls", &json!({"path":path,"limit":100}));
        assert_eq!(whole["rows"].as_array().unwrap().len(), 17);
        let expected = whole["actions"].as_array().unwrap();
        assert!(expected.len() > 23);
        for limit in [40, 17, 20, 31, 7] {
            let mut args = json!({"path":path,"limit":limit});
            let mut rows = Vec::new();
            let mut seen = Vec::new();
            loop {
                let page = client.tool("tilo_ls", &args);
                rows.extend(page["rows"].as_array().unwrap().iter().cloned());
                seen.extend(page["actions"].as_array().unwrap().iter().cloned());
                assert!(rows.len() <= 17 && seen.len() <= expected.len());
                if page["next_cursor"].is_null() {
                    break;
                }
                assert!(
                    !page["rows"].as_array().unwrap().is_empty()
                        || !page["actions"].as_array().unwrap().is_empty()
                );
                args["cursor"] = page["next_cursor"].clone();
            }
            assert_eq!(&rows, whole["rows"].as_array().unwrap());
            assert_eq!(&seen, expected);
        }

        let first = client.tool("tilo_ls", &json!({"path":path,"limit":40}));
        let next = json!({"path":path,"limit":40,"cursor":first["next_cursor"]});
        drop(client);
        let mut client = PersonMcp::open(profile);
        let rest = client.tool("tilo_ls", &next);
        assert_eq!(rest["actions"].as_array().unwrap(), &expected[23..]);
        client.new_note(&json!({"title":"Later parcel"}));
        let stale = client.request("tools/call", &json!({"name":"tilo_ls","arguments":next}));
        assert_eq!(stale["isError"], true);
        assert_eq!(
            stale["structuredContent"]["error"]["code"],
            "stale_revision"
        );
        let fresh = client.tool("tilo_ls", &json!({"path":path,"limit":100}));
        assert_eq!(fresh["rows"].as_array().unwrap().len(), 18);
    });
}

#[test]
fn a_reopened_notebook_starts_a_new_directory_reading() {
    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let mut client = PersonMcp::open(profile);
        for n in 0..31 {
            client.new_note(&json!({"title":format!("Folder {n}")}));
        }
        let path = "so.tilo.notes/Notes";
        let list = json!({"path":path,"limit":40});
        let before = client.tool("tilo_ls", &list);
        assert_eq!(before["rows"].as_array().unwrap().len(), 31);
        assert_eq!(before["actions"].as_array().unwrap().len(), 9);
        assert!(before["next_cursor"].is_string());
        drop(client);
        drop(running);

        let _reopened = tilo_runtime::daemon::Running::start(profile).unwrap();
        let mut client = PersonMcp::open(profile);
        let old = json!({"path":path,"limit":40,"cursor":before["next_cursor"]});
        let stale = client.request("tools/call", &json!({"name":"tilo_ls","arguments":old}));
        assert_eq!(stale["isError"], true);
        assert_eq!(
            stale["structuredContent"]["error"]["code"],
            "stale_revision"
        );
        let whole = client.tool("tilo_ls", &json!({"path":path,"limit":100}));
        assert_eq!(whole["rows"], before["rows"]);
        for limit in [31, 40] {
            let first = client.tool("tilo_ls", &json!({"path":path,"limit":limit}));
            assert_eq!(first["rows"], whole["rows"]);
            let next = json!({"path":path,"limit":limit,"cursor":first["next_cursor"]});
            let last = client.tool("tilo_ls", &next);
            if limit == 40 {
                use tilo_test_env::SpawnUnderEnvLock as _;

                let cli = tilo_test_env::sibling_binary("tilo-cli", "tilo");
                let cursor = first["next_cursor"].as_str().unwrap();
                let output = std::process::Command::new(cli)
                    .env(tilo_machine::DAEMON_PROFILE_VAR, profile)
                    .args(["--json", "ls", path, "--cursor", cursor])
                    .output_locked()
                    .unwrap();
                assert!(output.status.success());
                let listed: Value = serde_json::from_slice(&output.stdout).unwrap();
                assert_eq!(listed["rows"], last["rows"]);
                assert_eq!(listed["actions"], last["actions"]);
                assert!(listed["next_cursor"].is_null());
            }
            assert!(last["next_cursor"].is_null());
            assert!(last["rows"].as_array().unwrap().is_empty());
            let mut actions = first["actions"].as_array().unwrap().clone();
            actions.extend(last["actions"].as_array().unwrap().iter().cloned());
            assert_eq!(&actions, whole["actions"].as_array().unwrap());
        }
    });
}

#[test]
fn cold_note_origin_survives_reopening() {
    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let mut client = PersonMcp::open(profile);
        let sibling = client.new_note(&json!({"title":"Brief","body":"Keep me"}));
        let mut task = |title: &str| {
            let reply = client.tool("tilo_do",&json!({"path":"so.tilo.tasks#new_task","args":{"title":title,"notes":"Meet at the gallery"}}));
            assert_eq!(reply["status"], "ok");
            format!(
                "tl:so.tilo.tasks:{}",
                reply["result"]["id"].as_str().unwrap()
            )
        };
        let other = task("Rota");
        let source = task("Brief");
        let list = |client: &mut PersonMcp, app: &str, kind: &str| {
            let page = client.tool("tilo_ls", &json!({"path":app,"limit":100}));
            page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["kind"] == kind && (app == "notes" || r["id"] == source))
                .unwrap()["path"]
                .as_str()
                .unwrap()
                .to_owned()
        };
        let path = list(&mut client, "tasks", "tl.so.tilo.tasks.Task");
        let made = client.tool(
            "tilo_do",
            &json!({"path":format!("{path}#write_note"),"args":{}}),
        );
        assert_eq!(made["status"], "ok");
        let note = &made["resources"][0];
        let local = note
            .as_str()
            .unwrap()
            .strip_prefix("tl:so.tilo.notes:")
            .unwrap();
        assert_eq!(made["result"]["id"], local);
        let read = |client: &mut PersonMcp, id: &str| {
            let page = client.tool("tilo_ls", &json!({"path":"notes","limit":100}));
            let matches: Vec<_> = page["rows"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|r| r["id"] == format!("tl:so.tilo.notes:{id}"))
                .collect();
            let [row] = matches.as_slice() else {
                panic!("one exact note")
            };
            assert_eq!(row["reads"], true);
            let answer = client.tool("tilo_read", &json!({"path":row["path"]}));
            let record = &answer["fields"];
            assert_eq!(record["id"], id);
            assert_eq!(record["fields"]["title"], "Brief");
            record.clone()
        };
        let original = read(&mut client, local);
        assert_eq!(original["fields"]["body"], "Meet at the gallery");
        assert_eq!(original["created"]["from"], source);
        let existing = read(&mut client, sibling["id"].as_str().unwrap());
        assert_eq!(existing["fields"]["body"], "Keep me");
        let book = list(&mut client, "notes", "tl.so.tilo.notes.Notebook");
        let check = |client: &mut PersonMcp| {
            for (id, count) in [(&source, 1), (&other, 0)] {
                let result=client.tool("tilo_do",&json!({"path":format!("{book}#read"),"args":{"field":"notes","where":{"from":id},"limit":20}}));
                assert_eq!(result["status"], "ok");
                let page = &result["result"]["fields"]["notes"];
                assert_eq!(page["count"], count);
                if count == 1 {
                    let item = &page["items"][0];
                    assert_eq!(&item["item"], note);
                    assert_eq!(item["created"]["from"], source);
                }
            }
        };
        check(&mut client);
        drop(client);
        drop(running);
        for tasks_first in [false, true] {
            let _running = tilo_runtime::daemon::Running::start(profile).unwrap();
            let mut client = PersonMcp::open(profile);
            if tasks_first {
                assert_eq!(list(&mut client, "tasks", "tl.so.tilo.tasks.Task"), path);
            }
            check(&mut client);
            assert_eq!(
                list(&mut client, "notes", "tl.so.tilo.notes.Notebook"),
                book
            );
            let mut fresh = PersonMcp::open(profile);
            assert_eq!(read(&mut fresh, local), original);
            assert_eq!(read(&mut fresh, sibling["id"].as_str().unwrap()), existing);
            check(&mut fresh);
        }
    });
}
