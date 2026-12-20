//! The device's one search index, kept by its daemon: an app publishes what it holds on its
//! connection to the daemon, and every caller of `search#find` (the person's palette over the
//! shell link, an agent, another device over `tilo-actions/1`) is answered from that index with
//! only what it may read.

#![cfg(unix)]

use std::time::Duration;

use runtime_collab::ShellClient;
use serde_json::json;
use tilo_actions::ActionAddress;
use tilo_actions::remote::{ActionProvider as _, CatalogueQuery};
use tilo_session_client::daemon_documents::{DaemonSearch, DaemonShell};
use tilo_workspace_records::search::{
    Answers as _, Found, SearchAction, Within, found_in, request,
};

use crate::language::host;

const NOTES: &str = "so.tilo.notes";
const TITLE: &str = "Zanzibar itinerary";

/// The person's palette: the search it asks over the shell link the daemon hands the shell.
fn palette(host: &host::Host) -> DaemonSearch {
    let link = host.daemon().shell_link().unwrap();
    link.set_nonblocking(true).unwrap();
    let link = ShellClient::open(
        tokio::net::UnixStream::from_std(link).unwrap(),
        tilo_action_calls::serve,
    )
    .0;
    DaemonSearch(DaemonShell::new(
        Ok(link),
        tokio::runtime::Handle::current(),
    ))
}

fn titles(found: &[Found]) -> Vec<String> {
    found.iter().map(|found| found.label.clone()).collect()
}

/// A note made in a running Notes is found by the person's palette, through the daemon, by its
/// title, and opens Notes at it; a key the workspace does not know finds nothing of it.
#[test]
fn what_an_app_publishes_is_found_through_the_daemon_by_whoever_may_read_it() {
    host::run_with(&["notes"], |host| async move {
        let (daemon, caller, workspace) =
            (host.daemon(), host.caller(), host.workspace().to_owned());
        // Notes runs: its window is the app, publishing what it holds to the daemon.
        let opened = {
            let (daemon, caller, workspace) = (daemon.clone(), caller.clone(), workspace.clone());
            tokio::task::spawn_blocking(move || {
                let link = daemon
                    .open_view(&caller, NOTES, &workspace, None, None)
                    .expect("the view opens");
                let mut window = tilo_server_protocol::page::window::WindowLink::over(link);
                window.open(None).expect("its window answers the page");
                window
            })
            .await
            .unwrap()
        };

        // The person makes a note through the one dispatch, by the action Notes publishes.
        let dispatch = host.dispatch();
        let new_note = tilo_test_env::within("Notes publishes its notebook", async {
            loop {
                let page = dispatch
                    .query(
                        &caller,
                        CatalogueQuery {
                            app_id: Some(NOTES.into()),
                            ..CatalogueQuery::default()
                        },
                    )
                    .await
                    .and_then(Result::ok);
                let row = page.and_then(|page| {
                    page.rows.into_iter().find(|row| {
                        row.action
                            .as_ref()
                            .is_some_and(|action| action.address.action == "new_note")
                    })
                });
                if let Some(row) = row {
                    return row;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let made = host::call(
            &new_note.provider,
            ActionAddress::new(&new_note.resource.id, "new_note"),
            &json!({ "title": TITLE }),
        );
        dispatch
            .invoke(&caller, made)
            .await
            .expect("the dispatch answers")
            .expect("the note is made");

        // The palette finds it through the daemon, and opens Notes at it.
        let palette = palette(&host);
        let hits = tilo_test_env::within("the note is found", async {
            loop {
                let hits = looked(&palette, &caller, "zanzibar").await;
                if titles(&hits).iter().any(|title| title == TITLE) {
                    return hits;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let note = hits.iter().find(|found| found.label == TITLE).unwrap();
        assert_eq!(note.app.as_deref(), Some(NOTES), "{note:?}");
        assert_eq!(
            note.workspace.as_deref(),
            Some(workspace.as_str()),
            "{note:?}"
        );
        assert!(
            note.open.is_some(),
            "the result opens Notes at the note: {note:?}"
        );

        // A key the workspace does not know asks the same search over the device link.
        let visitor = host.visitor(&workspace).await;
        let asked = visitor
            .send(request(&SearchAction::Find {
                needle: "zanzibar".to_owned(),
                within: None,
            }))
            .await;
        let seen = match asked {
            Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                found_in(&output).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        assert!(
            !titles(&seen).iter().any(|title| title == TITLE),
            "a key the workspace does not know finds nothing of the note: {seen:?}"
        );
        drop(opened);
    });
}

/// What `search` finds of `word` as `caller`, now: none while the device does not answer.
async fn looked(
    search: &DaemonSearch,
    caller: &tilo_actions::remote::Caller,
    word: &str,
) -> Vec<Found> {
    search
        .find_within(caller, word, &Within::default())
        .await
        .and_then(Result::ok)
        .unwrap_or_default()
}

/// What the person's palette finds of `word` now, by title.
async fn palette_finds(
    palette: &DaemonSearch,
    caller: &tilo_actions::remote::Caller,
    word: &str,
) -> Vec<String> {
    titles(&looked(palette, caller, word).await)
}

/// A task written into the workspace's resource store with no window of Tasks open, as the
/// daemon's own roles write one (an agent's turn, a program's step), is found by the person's
/// palette: the daemon reads the app's resources from the store as the person reads them, through
/// the same code a window publishes with. Once the task is deleted, search loses it.
#[test]
fn a_task_no_window_wrote_is_found_from_the_store_and_lost_once_deleted() {
    use tilolang_workspace as tl;
    use tl::runtime::{ResourceRef, Value};

    const TASKS: &str = "so.tilo.tasks";
    const WRITTEN: &str = "Quokka census";

    host::run(|host| async move {
        let (caller, workspace) = (host.caller(), host.workspace().to_owned());
        let workspaces = host.daemon().workspaces().clone();
        let tasks = tl::records::built_in(TASKS)
            .unwrap()
            .expect("Tasks is built in");
        let person = tl::records::member(tilo_actions::MemberId::person(host.person()));

        // The task is written through Tasks' own action over the workspace's store: no window of
        // Tasks runs, so nothing publishes it to search but the daemon reading the store.
        let who = person.clone();
        let (id, ty) = tl::records::with_tl_record(
            &workspaces,
            &workspace,
            &tasks,
            (person.clone(), host.person()),
            move |opened| {
                opened.open_root()?;
                let made = opened.invoke(
                    &who,
                    (TASKS, "new_tasks"),
                    vec![
                        Value::List(vec![Value::Text(WRITTEN.to_owned())]),
                        Value::Opt(None),
                    ],
                    None,
                )?;
                match made {
                    Value::List(made) => match made.first() {
                        Some(Value::Ref(task)) => {
                            Ok((task.target.id_string(), task.target.ty.clone()))
                        }
                        other => Err(format!("new_tasks made {other:?}")),
                    },
                    other => Err(format!("new_tasks made {other:?}")),
                }
            },
        )
        .await
        .expect("the task is written");

        let palette = palette(&host);
        tilo_test_env::within("the task is found", async {
            while !palette_finds(&palette, &caller, "quokka")
                .await
                .iter()
                .any(|title| title == WRITTEN)
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;

        let who = person.clone();
        tl::records::with_tl_record(
            &workspaces,
            &workspace,
            &tasks,
            (person, host.person()),
            move |opened| {
                let task = ResourceRef::parse_id(&id, ty).ok_or("the task's id parses")?;
                opened
                    .invoke(&who, (TASKS, "remove"), vec![Value::resource(&task)], None)
                    .map(drop)
            },
        )
        .await
        .expect("the task is deleted");
        tilo_test_env::within("the deleted task is gone from search", async {
            while palette_finds(&palette, &caller, "quokka")
                .await
                .iter()
                .any(|title| title == WRITTEN)
            {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
    });
}

/// What `member` finds of `word` asking the daemon's search over the device link, by title: none
/// when it is refused.
async fn asked_over_the_link(member: &host::Member, word: &str) -> Vec<String> {
    let asked = member
        .send(request(&SearchAction::Find {
            needle: word.to_owned(),
            within: None,
        }))
        .await;
    match asked {
        Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
            titles(&found_in(&output).unwrap_or_default())
        }
        _ => Vec::new(),
    }
}

/// The search `member` asks over the device link for `word`, as it is answered.
async fn search_over_the_link(
    member: &host::Member,
    word: &str,
) -> Result<tilo_actions::InvocationUpdate, tilo_actions::remote::ActionCallError> {
    member
        .send(request(&SearchAction::Find {
            needle: word.to_owned(),
            within: None,
        }))
        .await
}

/// The computer that keeps a workspace searches it for its members alone: a device of someone
/// the workspace has no place for is refused as a stranger, and a member the owner removed is
/// refused from then on, told why.
#[test]
fn a_stranger_and_a_removed_member_search_nothing_through_the_owners_computer() {
    host::run(|host| async move {
        let workspace = host.workspace().to_owned();
        let (key, cert) = host::stranger("Mallory");
        let stranger = host.dial(key, Some(cert), &workspace).await;
        let asked = search_over_the_link(&stranger, "wombat").await;
        assert!(
            matches!(
                asked,
                Err(tilo_actions::remote::ActionCallError::NotPermitted)
            ),
            "a device of no member searches nothing: {asked:?}"
        );

        let (grace, user) = host.other_person("Grace", &workspace).await;
        let asked = search_over_the_link(&grace, "wombat").await;
        assert!(
            matches!(asked, Ok(tilo_actions::InvocationUpdate::Succeeded { .. })),
            "a member searches the workspace: {asked:?}"
        );
        host.remove_person(&workspace, user).await;
        let asked = search_over_the_link(&grace, "wombat").await;
        let Err(tilo_actions::remote::ActionCallError::Refused { reason }) = &asked else {
            panic!("a removed member searches nothing: {asked:?}");
        };
        assert!(reason.contains("not a member"), "{reason}");
    });
}

/// A conversation the person keeps with themselves in Chat (a `Direct` whose only person is
/// them) is sealed to them by the store. The daemon reads Chat's resources from the store as the
/// person, and keeps all of Chat's entries in one slot, which another member of the workspace
/// who reads Chat passes: the person's palette finds what they wrote to themselves, and the other
/// member, asking over the device link, finds what was said in a channel and nothing of it.
#[test]
fn a_conversation_sealed_to_its_people_is_found_by_them_alone() {
    use tilolang_workspace as tl;
    use tl::runtime::{Value, rich::RichValue};

    const CHAT: &str = "so.tilo.chat";
    const SEALED: &str = "Wombat salaries are due";
    const SHARED: &str = "Wombat picnic at noon";
    // A message's result reads as the line around what was typed: each is told by a word of its
    // own.
    const SEALED_WORD: &str = "salaries";
    const SHARED_WORD: &str = "picnic";

    host::run(|host| async move {
        let (caller, workspace) = (host.caller(), host.workspace().to_owned());
        // Someone else is a member of the workspace.
        let (grace, _) = host.other_person("Grace", &workspace).await;
        let workspaces = host.daemon().workspaces().clone();
        let chat = tl::records::built_in(CHAT)
            .unwrap()
            .expect("Chat is built in");
        let person = tl::records::member(tilo_actions::MemberId::person(host.person()));

        // Written through Chat's own actions over the workspace's store, no window of Chat open:
        // a channel's message, and a message the person writes to themselves.
        let who = person.clone();
        tl::records::with_tl_record(
            &workspaces,
            &workspace,
            &chat,
            (person, host.person()),
            move |opened| {
                let all = Value::resource(&opened.open_root()?);
                let rich = |text: &str| Value::Rich(RichValue::from_text(text));
                let general = opened.invoke(
                    &who,
                    (CHAT, "new_channel"),
                    vec![all.clone(), Value::text("general")],
                    None,
                )?;
                opened.invoke(&who, (CHAT, "send"), vec![general, rich(SHARED)], None)?;
                opened
                    .invoke(
                        &who,
                        (CHAT, "write_to"),
                        vec![all, Value::Actor(who.clone()), rich(SEALED)],
                        None,
                    )
                    .map(drop)
            },
        )
        .await
        .expect("Chat is written");

        let palette = palette(&host);
        tilo_test_env::within("the person finds both messages", async {
            loop {
                let found = palette_finds(&palette, &caller, "wombat").await;
                if [SEALED_WORD, SHARED_WORD]
                    .iter()
                    .all(|word| found.iter().any(|title| title.contains(word)))
                {
                    return;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;

        // Grace reads Chat: she finds the channel's message, from the same slot.
        let seen = tilo_test_env::within("Grace finds the channel's message", async {
            loop {
                let seen = asked_over_the_link(&grace, "wombat").await;
                if seen.iter().any(|title| title.contains(SHARED_WORD)) {
                    return seen;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        assert!(
            !seen.iter().any(|title| title.contains(SEALED_WORD)),
            "nothing of the person's conversation with themselves is found by Grace: {seen:?}"
        );
    });
}

/// With no desktop session serving this computer, the daemon's `find` still answers at once with
/// what it holds itself (Settings' pages, the installed apps), and nothing of the person's home
/// folder: only the session reads that, and the daemon does not wait for one to come.
#[test]
fn with_no_session_find_answers_everything_else_at_once_and_no_home_files() {
    use tilo_workspace_records::search::{
        FOUND_APP, FOUND_HOME_FILE, FOUND_HOME_FOLDER, FOUND_SETTINGS,
    };
    host::run_with(&["notes"], |host| async move {
        let (palette, caller) = (palette(&host), host.caller());
        let asks = [("bluetooth", FOUND_SETTINGS), ("notes", FOUND_APP)];
        // The first ask builds what the daemon answers from (its index's first generation,
        // Settings' pages); a wait for a session would be paid on every ask, so the second is
        // timed.
        for (needle, _) in asks {
            looked(&palette, &caller, needle).await;
        }
        for (needle, kind) in asks {
            let asked = std::time::Instant::now();
            let found = looked(&palette, &caller, needle).await;
            let took = asked.elapsed();
            assert!(
                found.iter().any(|found| found.kind == kind),
                "{needle:?} finds a {kind} row: {found:?}"
            );
            assert!(
                !found
                    .iter()
                    .any(|found| found.kind == FOUND_HOME_FILE || found.kind == FOUND_HOME_FOLDER),
                "no session, no home files: {found:?}"
            );
            assert!(
                took < Duration::from_secs(1),
                "{needle:?} is answered without waiting for a session: {took:?}"
            );
        }
    });
}

/// A desktop session serving this computer's seat answers for the person's home folder: the
/// daemon's `find` asks it with the grant the caller holds, decided at the device's home setting
/// by the one policy decision, and leaves it to the session to keep to that grant. The device's
/// own person reaches the whole home folder and finds a home file by its name, and so does an
/// agent acting for them, as it reaches the rest of their device's settings; for a key the
/// workspace does not know, the home folder is not asked and nothing of it is found.
#[test]
fn the_home_folder_is_asked_with_the_callers_grant_and_a_caller_without_one_finds_none_of_it() {
    use std::sync::Arc;
    use tilo_actions::remote::{CataloguePage, InvokeArgument, TestProvider};
    use tilo_workspace_records::search::{FOUND_HOME_FILE, HomeFind, HomeGrant};

    const PLAN: &str = "zephyr-plan.txt";
    host::run_with(&["notes"], |host| async move {
        // The session's part, as `home_files#find` answers it: the plan, where the grant reaches
        // the folder it is in.
        let seat = Arc::new(
            TestProvider::new()
                .with_catalogue(|_, query| {
                    Ok(CataloguePage::from_rows("1".into(), Vec::new(), &query))
                })
                .completing(|request| {
                    // The daemon asks the seat for more than the home folder (its settings, its
                    // screens): this stands in for the session's home folder alone.
                    if request.target.address.resource != tilo_app_host::seat::calls::HOME_FILES {
                        return tilo_actions::ActionOutput::default();
                    }
                    let InvokeArgument::Json(arguments) = &request.argument else {
                        panic!("the home folder is asked with a JSON object: {request:?}");
                    };
                    let find: HomeFind =
                        serde_json::from_value(serde_json::Value::Object(arguments.clone()))
                            .expect("the daemon asks with a home find");
                    let found = (find.needle.contains("zephyr")
                        && find.grant.reaches(std::path::Path::new("Documents")))
                    .then(|| Found {
                        resource: format!("file:///home/person/Documents/{PLAN}"),
                        kind: FOUND_HOME_FILE.to_owned(),
                        label: PLAN.to_owned(),
                        subtitle: Some("Documents".to_owned()),
                        rank: Some(100),
                        ..Found::default()
                    });
                    tilo_actions::ActionOutput {
                        value: Some(json!(found.into_iter().collect::<Vec<_>>())),
                        ..tilo_actions::ActionOutput::default()
                    }
                }),
        );
        let link = host.daemon().shell_link().unwrap();
        link.set_nonblocking(true).unwrap();
        let shell = ShellClient::open(
            tokio::net::UnixStream::from_std(link).unwrap(),
            tilo_action_calls::serve,
        )
        .0;
        let page = CataloguePage::from_rows("1".into(), Vec::new(), &CatalogueQuery::default());
        let _served = shell
            .provide(tilo_app_host::seat::PROVIDER, &page, Arc::clone(&seat) as _)
            .await
            .expect("the seat is served over the shell's link");
        let asked = |seat: &TestProvider| -> Vec<HomeFind> {
            seat.asked()
                .into_iter()
                .filter(|request| {
                    request.target.address.resource == tilo_app_host::seat::calls::HOME_FILES
                })
                .filter_map(|request| match request.argument {
                    InvokeArgument::Json(arguments) => {
                        serde_json::from_value(serde_json::Value::Object(arguments)).ok()
                    }
                    _ => None,
                })
                .collect()
        };

        // The person finds the plan by its name, the session asked with the whole home folder:
        // their palette asks over the same link that serves the seat, as their session's does.
        let palette = DaemonSearch(DaemonShell::new(
            Ok(shell.clone()),
            tokio::runtime::Handle::current(),
        ));
        let found = tilo_test_env::within("the person's home file is found", async {
            loop {
                let found = looked(&palette, &host.caller(), "zephyr").await;
                if found.iter().any(|found| found.label == PLAN) {
                    return found;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let plan = found.iter().find(|found| found.label == PLAN).unwrap();
        assert_eq!(plan.kind, FOUND_HOME_FILE, "{plan:?}");
        let grants: Vec<HomeGrant> = asked(&seat).into_iter().map(|find| find.grant).collect();
        assert!(
            !grants.is_empty() && grants.iter().all(|grant| *grant == HomeGrant::whole()),
            "the person's find asks with the whole home folder: {grants:?}"
        );

        // An agent acting for the person reaches their device's settings, the home folder's
        // among them, as the person does.
        let agent = host.agent();
        let (said, failed) =
            host::said(&agent.tool("tilo_find", &json!({"query": "zephyr"})).await);
        assert!(
            !failed && said.contains(PLAN),
            "an agent acting for the person finds their home file: {said}"
        );

        let before = asked(&seat).len();

        // A key the workspace does not know asks the same search over the device link.
        let visitor = host.visitor(host.workspace()).await;
        let seen = match visitor
            .send(request(&SearchAction::Find {
                needle: "zephyr".to_owned(),
                within: None,
            }))
            .await
        {
            Ok(tilo_actions::InvocationUpdate::Succeeded { output, .. }) => {
                found_in(&output).unwrap_or_default()
            }
            _ => Vec::new(),
        };
        assert!(
            !seen.iter().any(|found| found.label == PLAN),
            "a key the workspace does not know finds nothing of the home folder: {seen:?}"
        );
        assert_eq!(
            asked(&seat).len(),
            before,
            "the home folder is not asked for a key the workspace does not know"
        );
    });
}

/// A window on the person's layout is found by what the shell calls it: the agent opens Sheets,
/// its window reaches the person's layout, and the person's palette finds that window through the
/// daemon, and activates it when chosen.
#[test]
fn a_window_on_the_persons_layout_is_found_by_its_name() {
    use tilo_workspace_records::search::FOUND_WINDOW;
    host::run_with(&["sheets"], |host| async move {
        let agent = host.agent();
        let (opened, failed) =
            crate::language::agent_fixture::act(&agent, "sheets#open", json!({})).await;
        assert!(!failed, "the agent opens Sheets: {opened}");
        let (palette, caller) = (palette(&host), host.caller());
        let deadline = std::time::Instant::now() + Duration::from_secs(30);
        let window = loop {
            let found = looked(&palette, &caller, "sheets").await;
            if let Some(window) = found.into_iter().find(|found| found.kind == FOUND_WINDOW) {
                break window;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "the Sheets window is never found by its name"
            );
            tokio::time::sleep(Duration::from_millis(100)).await;
        };
        assert_eq!(window.open.as_deref(), Some("activate"), "{window:?}");
        assert!(
            window.arguments.contains_key("window"),
            "it names the window it activates: {window:?}"
        );

        // The agent finds the same window, as the action that brings it forward, and runs it at
        // the path its find names.
        let args = serde_json::Value::Object(window.arguments.clone());
        let opens = format!("#activate  {}  with {args}", window.label.trim());
        let (said, failed) =
            host::said(&agent.tool("tilo_find", &json!({"query": "sheets"})).await);
        let path = said
            .lines()
            .filter(|_| !failed)
            .find_map(|line| line.split_once(&opens).map(|(layout, _)| layout))
            .unwrap_or_else(|| panic!("the agent finds the window as `…{opens}`: {said}"));
        let (activated, failed) =
            crate::language::agent_fixture::act(&agent, &format!("{path}#activate"), args).await;
        assert!(!failed, "the agent brings the window forward: {activated}");
    });
}

/// A typed resource result, kept as a reference for the next MCP call.
async fn made_ref(agent: &host::Agent, path: &str, args: serde_json::Value) -> serde_json::Value {
    let reply = agent
        .tool_structured("tilo_do", &json!({"path":path,"args":args}))
        .await;
    let result = &reply["structuredContent"];
    assert_eq!(result["status"], "ok", "{path}");
    let v = &result["result"];
    json!({"app":v["app"],"kind":v["kind"],"id":v["id"],"label":v["label"]})
}

/// A key lookup may see only one row of a directory. The path it returns must still
/// read that row when another note under a different parent has the same title.
#[test]
fn keyed_note_paths_round_trip_across_parents() {
    host::run_deciding(&[], |host| async move {
        let agent = host.agent();
        let create = "so.tilo.notes#new_note";
        for (parent, body) in [
            ("North dispatch", "North bay"),
            ("South dispatch", "South bay"),
        ] {
            let at = made_ref(&agent, create, json!({"title":parent})).await;
            made_ref(
                &agent,
                create,
                json!({"parent":at,"title":"Gate change","body":body}),
            )
            .await;
        }
        let list = agent
            .tool_structured("tilo_ls", &json!({"path":NOTES,"kind":"resources"}))
            .await;
        let rows: Vec<_> = list["structuredContent"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["label"] == "Gate change")
            .collect();
        assert_eq!(rows.len(), 2);
        assert_ne!(rows[0]["key"], rows[1]["key"]);
        assert_eq!(rows[1]["name"], "Gate change 2");
        for (row, body) in rows.iter().zip(["North bay", "South bay"]) {
            let key = row["key"].as_str().unwrap();
            let id = key.strip_prefix("tl:so.tilo.notes:").unwrap();
            let asked = format!("{NOTES}/{}", id.rsplit('/').next().unwrap());
            for tool in ["tilo_read", "tilo_ls"] {
                let r = agent.tool_structured(tool, &json!({"path":asked})).await;
                let path = r["structuredContent"]["path"].as_str().unwrap();
                for address in [path, row["path"].as_str().unwrap()] {
                    let again = agent
                        .tool_structured("tilo_read", &json!({"path":address}))
                        .await;
                    let record = &again["structuredContent"]["fields"];
                    assert_eq!(record["id"], id, "{tool} returned {address}");
                    assert_eq!(record["fields"]["title"], "Gate change");
                    assert_eq!(record["fields"]["body"], body);
                }
            }
        }
        for tool in ["tilo_read", "tilo_ls"] {
            let missing = agent
                .tool_structured(
                    tool,
                    &json!({"path":"so.tilo.notes/i00000000000000000000000000000000"}),
                )
                .await;
            assert_eq!(missing["isError"], true);
        }
    });
}

fn made_path(v: &serde_json::Value) -> String {
    format!(
        "{}/{}",
        v["app"].as_str().unwrap(),
        v["id"].as_str().unwrap().rsplit('/').next().unwrap()
    )
}

/// A document's open action is common to its items. Each search result must
/// read the item that matched, even when it also made a note of the same name.
#[test]
fn scoped_find_keeps_each_task_address() {
    host::run_deciding(&[], |host| async move {
        let agent = host.agent();
        let project = made_ref(&agent, "so.tilo.tasks#new_project", json!({})).await;
        let mut tasks = Vec::new();
        let bays = ["North bay two gates", "South bay four ramps"];
        for notes in bays {
            tasks.push(
                made_ref(
                    &agent,
                    "so.tilo.tasks#new_task",
                    json!({"p":project,"title":"Receive crates","due":"2026-12-21","notes":notes}),
                )
                .await,
            );
        }
        assert_ne!(tasks[0]["id"], tasks[1]["id"]);
        let mut names = Vec::new();
        let mut cursor = serde_json::Value::Null;
        for _ in 0..10 {
            let page = agent
                .tool_structured(
                    "tilo_ls",
                    &json!({"path":"so.tilo.tasks","kind":"resources","limit":1,"cursor":cursor}),
                )
                .await;
            let content = &page["structuredContent"];
            let rows = content["rows"].as_array().unwrap();
            assert!(rows.len() <= 1);
            for row in rows.iter().filter(|row| row["label"] == "Receive crates") {
                names.push(row["name"].clone());
            }
            cursor = content["next_cursor"].clone();
            if cursor.is_null() {
                break;
            }
        }
        assert!(cursor.is_null());
        assert_eq!(names, [json!("Receive crates"), json!("Receive crates 2")]);
        let search = palette(&host);
        let caller = host.caller();
        for linked in [false, true] {
            if linked {
                made_ref(
                    &agent,
                    &format!("{}#write_note", made_path(&tasks[0])),
                    json!({}),
                )
                .await;
            }
            let ranked =
                tilo_test_env::within("both tasks and any linked note reach search", async {
                    loop {
                        let rows = looked(&search, &caller, "Receive crates").await;
                        let ids: Vec<_> = rows
                            .iter()
                            .filter_map(|row| row.arguments.get("anchor")?.as_str())
                            .filter_map(|id| id.strip_prefix("tl:so.tilo.tasks:"))
                            .map(str::to_owned)
                            .collect();
                        if ids.len() == 2
                            && (!linked
                                || rows
                                    .iter()
                                    .any(|r| r.resource.starts_with("tl:so.tilo.notes:")))
                        {
                            break ids;
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                })
                .await;
            let r = agent
                .tool_structured(
                    "tilo_find",
                    &json!({"query":"Receive crates","app":"so.tilo.tasks","read":2}),
                )
                .await;
            let hits = r["structuredContent"]["hits"].as_array().unwrap();
            assert_eq!(hits.len(), 2, "{hits:?}");
            let previews = r["structuredContent"]["previews"].as_array().unwrap();
            assert_eq!(previews.len(), 2);
            for ((hit, id), preview) in hits.iter().zip(&ranked).zip(previews) {
                let index = tasks.iter().position(|t| t["id"] == *id).unwrap();
                assert_eq!(hit["label"], "Receive crates");
                assert_eq!(hit["path"], preview["path"]);
                assert!(hit["path"].as_str().unwrap().starts_with("tasks/"));
                assert!(hit["action"].is_null());
                assert!(hit.get("args").is_none());
                assert!(preview["text"].as_str().unwrap().contains(bays[index]));
                let read = agent
                    .tool_structured("tilo_read", &json!({"path":hit["path"]}))
                    .await;
                let record = &read["structuredContent"]["fields"];
                assert_eq!(record["id"], *id, "{hit}");
                assert_eq!(record["fields"]["title"], "Receive crates");
                assert_eq!(record["fields"]["due"], "2026-12-21");
                assert!(record["fields"]["notes"].to_string().contains(bays[index]));
            }
            let first = agent
                .tool_structured(
                    "tilo_find",
                    &json!({"query":"  RECEIVE   crates ","app":" Tasks ","limit":1}),
                )
                .await;
            assert_eq!(first["structuredContent"]["hits"], json!([hits[0]]));
            let south = agent
                .tool_structured("tilo_find", &json!({"query":"four ramps","app":"tasks"}))
                .await;
            let south_hits = south["structuredContent"]["hits"].as_array().unwrap();
            assert_eq!(south_hits.len(), 1);
            let south_read = agent
                .tool_structured("tilo_read", &json!({"path":south_hits[0]["path"]}))
                .await;
            assert_eq!(
                south_read["structuredContent"]["fields"]["id"],
                tasks[1]["id"]
            );
        }
        let empty = agent
            .tool_structured("tilo_find", &json!({"query":"four ramps","app":NOTES}))
            .await;
        assert_eq!(empty["structuredContent"]["hits"], json!([]));
        let missing = agent
            .tool_structured(
                "tilo_find",
                &json!({"query":"absentword","app":"so.tilo.no-such-app"}),
            )
            .await;
        assert_eq!(missing["isError"], true);
        let path = format!("{}#retitle", made_path(&tasks[1]));
        let renamed = agent
            .tool_structured(
                "tilo_do",
                &json!({"path":path,"args":{"title":"Inspect pallets"}}),
            )
            .await;
        assert_eq!(renamed["structuredContent"]["status"], "ok");
        tilo_test_env::within("the corrected title is indexed", async {
            while looked(&search, &caller, "Inspect pallets").await.is_empty() {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        for (query, expected) in [
            ("Receive crates", &tasks[0]),
            ("Inspect pallets", &tasks[1]),
        ] {
            let r = agent
                .tool_structured("tilo_find", &json!({"query":query,"app":"tasks"}))
                .await;
            let hits = r["structuredContent"]["hits"].as_array().unwrap();
            assert_eq!(hits.len(), 1);
            let read = agent
                .tool_structured("tilo_read", &json!({"path":hits[0]["path"]}))
                .await;
            assert_eq!(read["structuredContent"]["fields"]["id"], expected["id"]);
        }
    });
}

/// A literal title can also be the suffix that a listing gives its neighbour.
#[test]
fn literal_numbered_notes_keep_their_own_addresses() {
    host::run_deciding(&[], |host| async move {
        let agent = host.agent();
        let create = "so.tilo.notes#new_note";
        let parent = made_ref(&agent, create, json!({"title":"Town Hall"})).await;
        let mut notes = Vec::new();
        for (title, body, nested) in [
            ("Cue", "North entrance", false),
            ("Cue", "South stage", true),
            ("Cue 2", "Literal number", false),
            ("Café", "West entrance", false),
            ("Café", "East stage", true),
            ("Café 2", "Literal accent", false),
        ] {
            let at = nested.then_some(&parent);
            let note = made_ref(
                &agent,
                create,
                json!({"title":title,"parent":at,"body":body}),
            )
            .await;
            notes.push((note, title, body));
        }
        let mut saved = Vec::new();
        for moved in [false, true] {
            if moved {
                let r=agent.tool_structured("tilo_do",&json!({"path":"so.tilo.notes#move_after","args":{"moved":notes[0].0,"n":notes[2].0}})).await;
                assert_eq!(r["structuredContent"]["status"], "ok");
            }
            let mut whole = Vec::new();
            for limit in [100, 1] {
                let mut cursor = serde_json::Value::Null;
                let mut rows = Vec::new();
                for _ in 0..15 {
                    let page = agent
                        .tool_structured(
                            "tilo_ls",
                            &json!({"kind":"resources","path":NOTES,"limit":limit,"cursor":cursor}),
                        )
                        .await;
                    let content = &page["structuredContent"];
                    for row in content["rows"].as_array().unwrap() {
                        if let Some((note, title, body)) = notes.iter().find(|(note, _, _)| {
                            row["id"] == format!("tl:{NOTES}:{}", note["id"].as_str().unwrap())
                        }) {
                            assert_eq!(row["label"], *title);
                            let path = row["path"].as_str().unwrap().to_owned();
                            rows.push((note["id"].clone(), path, *body));
                        }
                    }
                    cursor = content["next_cursor"].clone();
                    if cursor.is_null() {
                        break;
                    }
                }
                assert!(cursor.is_null());
                assert_eq!(rows.len(), notes.len());
                if limit == 100 {
                    whole = rows;
                } else {
                    assert_eq!(rows, whole);
                }
            }
            if moved {
                assert_ne!(whole, saved);
            }
            let fresh = host.agent();
            for (id, path, body) in whole.iter().chain(&saved) {
                for session in [&agent, &fresh] {
                    let r = session
                        .tool_structured("tilo_read", &json!({"path":path}))
                        .await;
                    let fields = &r["structuredContent"]["fields"];
                    assert_eq!(fields["id"], *id, "FIND {body} via {path}");
                    assert_eq!(fields["fields"]["body"], *body);
                }
            }
            for query in ["Cue", "Café"] {
                let hits = tilo_test_env::within("all three note titles reach search", async {
                    loop {
                        let r = fresh
                            .tool_structured("tilo_find", &json!({"query":query,"app":NOTES}))
                            .await;
                        let hits = r["structuredContent"]["hits"].as_array().unwrap();
                        if hits.len() >= 3 {
                            break hits.clone();
                        }
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                })
                .await;
                assert_eq!(hits.len(), 3);
                let mut seen = std::collections::HashSet::new();
                for hit in hits {
                    let r = fresh
                        .tool_structured("tilo_read", &json!({"path":hit["path"]}))
                        .await;
                    let record = &r["structuredContent"]["fields"];
                    let id = record["id"].as_str().unwrap();
                    assert!(seen.insert(id.to_owned()));
                    let (_, title, body) =
                        notes.iter().find(|(note, _, _)| note["id"] == id).unwrap();
                    assert!(title.starts_with(query));
                    assert_eq!(hit["label"], *title);
                    assert_eq!(record["fields"]["title"], *title);
                    assert_eq!(record["fields"]["body"], *body);
                }
            }
            saved = whole;
        }
    });
}

/// Two different uploads of the same filename and heading create distinct notes.
#[test]
fn imported_revisions_keep_their_own_addresses() {
    use crate::language::files_support::{Session, put};

    host::run_deciding(&[], |host| async move {
        let agent = host.agent();
        let mut revisions = Vec::new();
        for body in ["Ten folding chairs", "Twelve folding chairs"] {
            let bytes = format!("# Room sheet\n\n{body}");
            let content = put(&Session::Agent(&agent), host.workspace(), bytes.as_bytes()).await;
            let file = json!({"content":content,"name":"Room sheet.md","media":"text/markdown","size":bytes.len()});
            let note = made_ref(
                &agent,
                "so.tilo.notes#import_markdown",
                json!({"file":file}),
            )
            .await;
            revisions.push((note, body));
        }
        assert_ne!(revisions[0].0["id"], revisions[1].0["id"]);
        let list = agent
            .tool_structured("tilo_ls", &json!({"path":NOTES,"kind":"resources"}))
            .await;
        let rows: Vec<_> = list["structuredContent"]["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|row| row["label"] == "Room sheet")
            .collect();
        assert_eq!(rows.len(), 2);
        let fresh = host.agent();
        for (note, body) in revisions {
            let id = note["id"].as_str().unwrap();
            let row = rows
                .iter()
                .find(|row| row["id"] == format!("tl:{NOTES}:{id}"))
                .unwrap();
            let key = format!("{NOTES}/{}", id.rsplit('/').next().unwrap());
            let keyed = agent
                .tool_structured("tilo_read", &json!({"path":key}))
                .await;
            assert_eq!(keyed["structuredContent"]["fields"]["id"], id);
            for path in [&row["path"], &keyed["structuredContent"]["path"]] {
                for session in [&agent, &fresh] {
                    let r = session
                        .tool_structured("tilo_read", &json!({"path":path}))
                        .await;
                    let record = &r["structuredContent"]["fields"];
                    assert_eq!(record["id"], id);
                    assert_eq!(record["fields"]["title"], "Room sheet");
                    assert_eq!(record["fields"]["body"], body);
                }
            }
        }
    });
}

#[test]
fn taking_back_an_insertion_keeps_a_later_paragraph_correction() {
    use serde_json::Value;
    use tilo_api::calls::Calls;

    async fn call(client: &Calls, tool: &str, args: Value) -> Value {
        client
            .typed(client.served_workspace(), tool, args, None)
            .await
            .expect("C01 typed call")
    }
    async fn act(client: &Calls, path: &str, args: Value) -> Value {
        let reply = call(
            client,
            "tilo_do",
            json!({"path":path,"args":args,"wait_ms":30000}),
        )
        .await;
        assert_eq!(reply["status"], "ok", "C01 {path}");
        reply
    }
    async fn read(client: &Calls, path: &str) -> Value {
        call(client, "tilo_read", json!({"path":path})).await["fields"].clone()
    }
    async fn find(client: &Calls, path: &str, text: &str, line: usize) -> Value {
        let reply = act(client, &format!("{path}#find_text"), json!({"text":text})).await;
        let hit = &reply["result"][0];
        assert_eq!(hit["at"], line, "C01 find");
        hit["block"].clone()
    }

    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let running = tilo_runtime::daemon::Running::start(profile).unwrap();
        let clients = |path: std::path::PathBuf| async move {
            let a = Calls::connect(Some(&path), None).await.unwrap();
            let b = Calls::connect(Some(&path), None).await.unwrap();
            assert!(a.served_workspace().is_some());
            assert_eq!(a.served_workspace(), b.served_workspace());
            (a, b)
        };
        let (path, other, untouched, expected) = runtime.block_on(async {
            let (a, b) = clients(running.native_socket().to_owned()).await;
            let make = "so.tilo.notes#new_note";
            let red = "Crème de tomate — red drawer.";
            let bottom = "Crème de tomate — bottom drawer.";
            let start = format!("Menu\n\nStock\n\n{red}");
            let note = act(&a, make, json!({"title":"Pantry","body":start})).await;
            let path = made_path(&note["result"]);
            let blank = act(&a, make, json!({"title":"Pantry"})).await;
            let other = made_path(&blank["result"]);
            assert_ne!(path, other);
            let untouched = read(&b, &other).await;
            let old = find(&a, &path, "Crème", 3).await;
            let at = find(&b, &path, "Stock", 2).await;
            let insert = act(
                &b,
                &format!("{path}#insert-block"),
                json!({"block":at,"text":"Basilic — top drawer."}),
            )
            .await;
            for c in [&a, &b] {
                assert_eq!(
                    read(c, &path).await["fields"]["body"],
                    format!("Menu\nBasilic — top drawer.\nStock\n{red}"),
                    "C01 insertion"
                );
            }
            let fresh = find(&a, &path, "Crème", 4).await;
            assert_ne!(old, fresh);
            let edit = act(
                &a,
                &format!("{path}#edit-block"),
                json!({"block":fresh,"before":red,"text":bottom}),
            )
            .await;
            assert_ne!(insert["invocation_id"], edit["invocation_id"]);
            for c in [&a, &b] {
                assert_eq!(
                    read(c, &path).await["fields"]["body"],
                    format!("Menu\nBasilic — top drawer.\nStock\n{bottom}"),
                    "C01 correction"
                );
            }
            let undo = call(
                &b,
                "tilo_status",
                json!({"invocation_id":insert["invocation_id"],"undo":true}),
            )
            .await;
            assert_eq!(undo["status"], "ok");
            let expected = format!("Menu\nStock\n{bottom}");
            for c in [&a, &b] {
                assert_eq!(read(c, &other).await, untouched);
                assert_eq!(
                    read(c, &path).await["fields"]["body"],
                    expected,
                    "C01 after undo"
                );
            }
            (path, other, untouched, expected)
        });
        drop(running);
        let reopened = tilo_runtime::daemon::Running::start(profile).unwrap();
        runtime.block_on(async {
            let (a, b) = clients(reopened.native_socket().to_owned()).await;
            for c in [&a, &b] {
                assert_eq!(read(c, &other).await, untouched);
                assert_eq!(
                    read(c, &path).await["fields"]["body"],
                    expected,
                    "C01 after restart"
                );
            }
        });
    });
}

#[test]
fn a_committed_append_reaches_search_without_a_rename() {
    host::run_deciding(&[], |host| async move {
        async fn hits(agent: &host::Agent, term: &str) -> Vec<serde_json::Value> {
            let answer = agent
                .tool_structured("tilo_find", &json!({"query":term,"app":NOTES}))
                .await;
            answer["structuredContent"]["hits"]
                .as_array()
                .expect("search results")
                .clone()
        }
        async fn verify(agent: &host::Agent, note: &serde_json::Value, term: &str) {
            let hit = tilo_test_env::within("the committed body reaches search", async {
                loop {
                    let rows = hits(agent, term).await;
                    if !rows.is_empty() {
                        assert_eq!(rows.len(), 1);
                        break rows[0].clone();
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await;
            for path in [made_path(note), hit["path"].as_str().unwrap().to_owned()] {
                let read = agent
                    .tool_structured("tilo_read", &json!({"path":path}))
                    .await;
                let record = &read["structuredContent"]["fields"];
                assert_eq!(record["id"], note["id"]);
                assert_eq!(record["fields"]["title"], "Checklist");
                assert!(record["fields"]["body"].as_str().unwrap().contains(term));
            }
        }
        let agent = host.agent();
        let create = "so.tilo.notes#new_note";
        let owner = host.person().to_owned();
        let workspace = host.workspace().to_owned();
        let blank = made_ref(&agent, create, json!({"title":"Checklist"})).await;
        let mut notes = Vec::new();
        for (parent, body) in [("East shelf", "saffron"), ("West shelf", "chicory")] {
            let at = made_ref(&agent, create, json!({"title":parent})).await;
            let note = made_ref(
                &agent,
                create,
                json!({"parent":at,"title":"Checklist","body":body}),
            )
            .await;
            notes.push((at, note));
        }
        verify(&agent, &notes[0].1, "saffron").await;
        verify(&agent, &notes[1].1, "chicory").await;
        for (i, before, text) in [(0, "saffron", "juniper"), (1, "chicory", "marigold")] {
            let path = made_path(&notes[i].1);
            let result = agent
                .tool_structured(
                    "tilo_do",
                    &json!({"path":format!("{path}#add_text"),"args":{"text":text}}),
                )
                .await;
            assert_eq!(
                result["structuredContent"]["status"], "ok",
                "{}",
                result["content"][0]["text"]
            );
            assert!(result["structuredContent"]["invocation_id"].is_string());
            let fresh = host.agent();
            let read = fresh
                .tool_structured("tilo_read", &json!({"path":path}))
                .await;
            let body = read["structuredContent"]["fields"]["fields"]["body"]
                .as_str()
                .unwrap();
            assert_eq!(body.split_whitespace().collect::<Vec<_>>(), [before, text]);
            verify(&fresh, &notes[i].1, text).await;
            verify(&fresh, &notes[i].1, before).await;
        }
        let path = made_path(&blank);
        let empty = agent
            .tool_structured("tilo_read", &json!({"path":path}))
            .await;
        assert_eq!(empty["structuredContent"]["fields"]["fields"]["body"], "");
        let added = agent
            .tool_structured(
                "tilo_do",
                &json!({"path":format!("{path}#add_text"),"args":{"text":"tarragon"}}),
            )
            .await;
        assert_eq!(added["structuredContent"]["status"], "ok");
        assert!(added["structuredContent"]["invocation_id"].is_string());
        verify(&agent, &blank, "tarragon").await;
        verify(&agent, &notes[0].1, "juniper").await;
        drop(agent);
        host.restart().await;
        assert_eq!(host.person(), owner);
        assert_eq!(host.workspace(), workspace);
        let fresh = host.agent();
        verify(&fresh, &blank, "tarragon").await;
        verify(&fresh, &notes[0].1, "juniper").await;
        verify(&fresh, &notes[1].1, "marigold").await;
        verify(&fresh, &notes[0].1, "saffron").await;
        verify(&fresh, &notes[1].1, "chicory").await;
    });
}

/// A task can write a note through its Notes dependency. Check whether that
/// publication also retains an earlier paragraph of a neighbouring note.
#[test]
fn paragraph_publishers_before_and_after_restart() {
    paragraph_restart(false);
}

#[test]
fn paragraph_publishers_rebuild_without_a_write() {
    paragraph_restart(true);
}

fn paragraph_restart(cold: bool) {
    use serde_json::Value;
    use tilo_api::calls::Calls;
    use tilo_runtime::daemon::Running;

    const OLD: &str = "Working width: 94 cm.";
    const NEW: &str = "Working width: 84 cm.";
    const SUBJECT: &str = "Jacquard frame";
    const CONTROL: &str = "Sample frame";

    async fn call(c: &Calls, tool: &str, args: Value) -> Value {
        c.typed(c.served_workspace(), tool, args, None)
            .await
            .unwrap_or_else(|_| panic!("{tool} refused"))
    }
    async fn act(c: &Calls, path: &str, args: Value) -> Value {
        let result = call(
            c,
            "tilo_do",
            json!({"path":path,"args":args,"wait_ms":30000}),
        )
        .await;
        assert!(
            result["status"] == "ok" && result["invocation_id"].is_string(),
            "action acknowledgement"
        );
        result["result"].clone()
    }
    async fn page(c: &Calls, query: &str, scoped: bool) -> Value {
        let mut args = json!({"query":query,"limit":3,"read":3});
        if scoped {
            args["app"] = json!(NOTES);
        }
        call(c, "tilo_find", args).await
    }
    async fn read(c: &Calls, path: &str) -> Value {
        call(c, "tilo_read", json!({"path":path})).await["fields"].clone()
    }
    fn body(first: &str, line: &str) -> String {
        format!("{first}\n{line}\nAllow clearance on both sides.")
    }
    async fn ready(c: &Calls, id: &Value, line: &str) {
        tilo_test_env::within("Notes paragraph publication", async {
            loop {
                let result = page(c, line, true).await;
                for hit in result["hits"].as_array().unwrap() {
                    if hit["label"] == line
                        && read(c, hit["path"].as_str().unwrap()).await["id"] == *id
                    {
                        return;
                    }
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
    }

    // The shell returns the publisher before MCP resolves and coalesces paths.
    // Count only exact paragraph destinations. Never print the keys or text.
    async fn publishers(
        running: &Running,
        c: &Calls,
        notes: &[Value; 2],
        phase: &str,
        linked: Option<&Value>,
    ) -> bool {
        let link = std::os::unix::net::UnixStream::from(
            running.link_shell(tilo_test_env::hang_left()).unwrap(),
        );
        link.set_nonblocking(true).unwrap();
        let shell = ShellClient::open(
            tokio::net::UnixStream::from_std(link).unwrap(),
            tilo_action_calls::serve,
        )
        .0;
        let search = DaemonSearch(DaemonShell::new(
            Ok(shell),
            tokio::runtime::Handle::current(),
        ));
        let workspace = c.served_workspace().unwrap();
        let person = running.person(tilo_test_env::hang_left()).unwrap();
        let caller = tilo_actions::remote::Caller::local_person(&person).in_workspace(workspace);
        let targets = notes
            .each_ref()
            .map(|n| format!("tl:{NOTES}:{}", n["id"].as_str().unwrap()));
        if let Some(linked) = linked {
            let expected = format!("tl:{NOTES}:{}", linked["id"].as_str().unwrap());
            tilo_test_env::within("linked note reaches the palette", async {
                loop {
                    let rows = search
                        .find(&caller, "Thread samples")
                        .await
                        .expect("palette")
                        .unwrap_or_else(|_| panic!("palette refused"));
                    if rows
                        .iter()
                        .any(|row| row.shows.as_ref().unwrap_or(&row.resource) == &expected)
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await;
        }
        // Read before any typed readiness assertion. These queries can warm the
        // index. A restart sample is not proof that a publication was rebuilt.
        let mut records = std::collections::BTreeMap::new();
        let mut publishers = std::collections::BTreeMap::new();
        let mut keys = std::collections::BTreeMap::new();
        let initial = matches!(phase, "before task" | "initial");
        let mut ok = true;
        for first in [true, false] {
            if !first {
                if initial {
                    ready(c, &notes[1]["id"], OLD).await;
                }
                ready(c, &notes[0]["id"], if initial { OLD } else { NEW }).await;
            }
            let mut exact = [[0usize; 3]; 2];
            for (query, words) in [OLD, NEW, "Working width"].into_iter().enumerate() {
                let rows = search
                    .find(&caller, words)
                    .await
                    .expect("search response")
                    .unwrap_or_else(|_| panic!("search refused"));
                eprintln!("{phase} first={first} query={query} raw={}", rows.len());
                for (rank, row) in rows.iter().enumerate() {
                    let shown = row.shows.as_ref().unwrap_or(&row.resource);
                    let destination = targets.iter().position(|id| id == shown);
                    let wording = [OLD, NEW].iter().position(|line| row.label == *line);
                    let source = match row.app.as_deref() {
                        Some(NOTES) => 0,
                        Some("so.tilo.tasks") => 1,
                        Some(_) => 2,
                        None => 3,
                    };
                    let record = row.record.as_ref().map(|id| {
                        let next = records.len();
                        *records.entry(id.clone()).or_insert(next)
                    });
                    let publisher = row.app.as_ref().map(|id| {
                        let next = publishers.len();
                        *publishers.entry(id.clone()).or_insert(next)
                    });
                    let key = row.key.as_ref().map(|id| {
                        let next = keys.len();
                        *keys.entry(id.clone()).or_insert(next)
                    });
                    let contains = [row.label.contains(OLD), row.label.contains(NEW)];
                    let open = row.open.as_deref() == Some("open");
                    let generic = row.kind == "record";
                    let timed = row.when.is_some();
                    let scoped = row.workspace.as_deref() == Some(workspace);
                    let anchor = row.arguments.get("anchor").and_then(Value::as_str);
                    // Search publishes Note.body by its stable field ID in apps/tl/notes/app.ids.
                    let second = anchor.is_some_and(|v| v == format!("{shown}#olsyp3aw.1"));
                    let paragraph = second && generic && open && !timed && row.arguments.len() == 1;
                    eprintln!(
                        "rank={rank} dest={destination:?} wording={wording:?} source={source} publisher={publisher:?} record={record:?} key={key:?} contains={contains:?} scoped={scoped} open={open} generic={generic} timed={timed} second={second} args={}",
                        row.arguments.len()
                    );
                    if destination.is_none() {
                        continue;
                    }
                    assert!(scoped && source < 3, "publisher scope");
                    if destination != Some(0) {
                        continue;
                    }
                    // Reject obsolete text even when its shape does not prove its origin.
                    if !first && contains[usize::from(initial)] {
                        ok = false;
                    }
                    if let Some(w) = wording
                        && paragraph
                        && query == w
                    {
                        exact[w][source] += 1;
                    }
                }
            }
            eprintln!("{phase} first={first} subject old/new by Notes/Tasks/other {exact:?}");
            if !first {
                ok &= exact[usize::from(!initial)][0] > 0;
            }
        }
        ok
    }

    async fn compare(c: &Calls, notes: &[Value; 2], phase: &str) -> bool {
        let initial = phase == "initial";
        let current = if initial { OLD } else { NEW };
        let mut ok = true;
        for (i, note) in notes.iter().enumerate() {
            let record = read(c, &made_path(note)).await;
            let (title, line) = if i == 0 {
                (SUBJECT, current)
            } else {
                (CONTROL, OLD)
            };
            assert!(
                record["id"] == note["id"]
                    && record["fields"]["title"] == title
                    && record["fields"]["body"] == body(title, line),
                "authoritative note"
            );
        }
        for scoped in [true, false] {
            for (index, query) in [OLD, NEW, "Working width"].into_iter().enumerate() {
                let result = page(c, query, scoped).await;
                let mut seen = [0usize; 2];
                let mut consistent = true;
                for hit in result["hits"].as_array().unwrap() {
                    let note_kind = matches!(
                        hit["kind"].as_str(),
                        Some("tl.so.tilo.notes.Note" | "notes.Note")
                    );
                    let action = hit["action"].as_str().is_some();
                    let timed = hit.get("when").is_some();
                    let args = hit.get("args").is_some();
                    let wording = [OLD, NEW].iter().position(|line| hit["label"] == *line);
                    eprintln!(
                        "{phase} scoped={scoped} query={index} note_kind={note_kind} action={action} timed={timed} args={args} wording={wording:?}"
                    );
                    let path = hit["path"].as_str().expect("unattributed result path");
                    let record = read(c, path).await;
                    let i = notes
                        .iter()
                        .position(|n| n["id"] == record["id"])
                        .expect("unattributed destination");
                    eprintln!("typed destination={i}");
                    seen[i] += 1;
                    let line = if i == 0 { current } else { OLD };
                    let preview = result["previews"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .find(|v| v["path"] == path)
                        .expect("matching preview");
                    let text = preview["text"].as_str().unwrap();
                    consistent &= hit["label"] == line
                        && text.contains(line)
                        && !text.contains(if line == OLD { NEW } else { OLD });
                }
                let expected = [
                    usize::from(query == current || index == 2),
                    usize::from(query != NEW),
                ];
                eprintln!(
                    "{phase} scoped={scoped} query={index} counts={seen:?} consistent={consistent}"
                );
                ok &= consistent && seen == expected;
            }
        }
        ok
    }

    host::in_own_process(|profile| {
        tilo_runtime::cli::decide_against_installed_surfaces();
        tilo_runtime::device::capabilities::mount(tilo_daemon::capabilities());
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        let running = Running::start(profile).unwrap();
        let owner = running.person(tilo_test_env::hang_left()).unwrap();
        let (notes, workspace, live) = runtime.block_on(async {
            let writer = Calls::connect(Some(running.native_socket()), None)
                .await
                .unwrap();
            let reader = Calls::connect(Some(running.native_socket()), None)
                .await
                .unwrap();
            let workspace = reader.served_workspace().unwrap().to_owned();
            assert!(
                writer.served_workspace() == Some(workspace.as_str()),
                "the writer must use the original workspace"
            );
            let make =
                |title: &str| json!({"title":title,"body":body(title,OLD).replace('\n',"\n\n")});
            let notes = [
                act(&writer, "so.tilo.notes#new_note", make(SUBJECT)).await,
                act(&writer, "so.tilo.notes#new_note", make(CONTROL)).await,
            ];
            assert!(
                notes[0]["id"] != notes[1]["id"],
                "the two notes must have distinct identities"
            );
            assert!(publishers(&running, &reader, &notes, "before task", None).await);
            let task = act(
                &writer,
                "so.tilo.tasks#new_task",
                json!({"title":"Thread samples","notes":"Check samples"}),
            )
            .await;
            let linked = act(
                &writer,
                &format!("{}#write_note", made_path(&task)),
                json!({}),
            )
            .await;
            assert!(linked["id"].is_string() && notes.iter().all(|n| n["id"] != linked["id"]));
            assert!(publishers(&running, &reader, &notes, "initial", Some(&linked)).await);
            assert!(compare(&reader, &notes, "initial").await);
            let path = made_path(&notes[0]);
            let matches = act(&writer, &format!("{path}#find_text"), json!({"text":OLD})).await;
            let hit = &matches[0];
            let block = hit["block"].as_str().unwrap();
            // Notes.find_text names the source field for edit-block, independently of search.
            let id = notes[0]["id"].as_str().unwrap();
            assert!(
                hit["at"] == 2 && hit["words"] == OLD && block == format!("tl:{NOTES}:{id}#body.1")
            );
            act(
                &writer,
                &format!("{path}#edit-block"),
                json!({"block":block,"before":OLD,"text":NEW}),
            )
            .await;
            let fresh = publishers(&running, &reader, &notes, "live", None).await;
            let visible = compare(&reader, &notes, "live").await;
            (notes, workspace, visible && fresh)
        });
        drop(running);
        if cold {
            let cache = profile.join("state/search/app-content");
            assert!(cache.read_dir().unwrap().next().is_some());
            std::fs::rename(&cache, cache.with_extension("previous")).unwrap();
        }
        let reopened = Running::start(profile).unwrap();
        assert!(
            reopened.person(tilo_test_env::hang_left()).unwrap() == owner,
            "the same owner must return after reopening"
        );
        runtime.block_on(async {
            let reader = Calls::connect(Some(reopened.native_socket()), None)
                .await
                .unwrap();
            assert!(
                reader.served_workspace() == Some(workspace.as_str()),
                "the reader must return to the original workspace"
            );
            let fresh = publishers(&reopened, &reader, &notes, "restart", None).await;
            let visible = compare(&reader, &notes, "restart").await;
            assert!(
                live && visible && fresh,
                "paragraph search across publishers"
            );
        });
    });
}
