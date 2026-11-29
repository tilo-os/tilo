#![allow(
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::future_not_send,
    reason = "one scenario in order, on a fixture that is not sent between tasks"
)]
//! The records a workspace keeps itself, read and listed through the one walk that reads every
//! app's resources: the person's devices, their list of workspaces and their accounts, the
//! workspace's people, its keys and its invocations. Each is a resource of its app's tree at the
//! path `tilo_read` takes it at, so the CLI, the migration and an agent reach them as they reach
//! any resource.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::language::host;
use crate::language::hosted_turns::CHAT_PACKAGE;

/// What `tilo_read` of `path` answered, as the resource it read: its fields.
async fn fields(agent: &host::Agent, path: &str) -> Value {
    let reply = agent
        .tool_structured("tilo_read", &json!({"path": path}))
        .await;
    assert_ne!(reply["isError"], true, "{path} reads: {reply}");
    reply["structuredContent"]["fields"].clone()
}

/// The rows `tilo_ls` of `path` lists, each by the path `tilo_read` takes it at.
async fn rows(agent: &host::Agent, path: &str) -> Vec<Value> {
    let reply = agent
        .tool_structured("tilo_ls", &json!({"path": path}))
        .await;
    assert_ne!(reply["isError"], true, "{path} lists: {reply}");
    reply["structuredContent"]["rows"]
        .as_array()
        .cloned()
        .unwrap_or_default()
}

#[test]
fn the_workspaces_own_records_are_read_and_listed_as_their_apps_resources() {
    let accounts = format!(
        "{}/{}",
        accounts::person::ACCOUNTS_OWNER,
        accounts::person::AccountList::kind()
    );
    let workspaces = format!(
        "{}/{}",
        tilo_user_identity::workspace_list::APP,
        tilo_user_identity::workspace_list::KIND
    );
    host::run(|host| async move {
        let agent = host.agent();
        let person = host.person();
        let mut read = String::new();

        // The person's devices, their names and what each keeps, listed by their app.
        let listed = rows(&agent, "so.tilo.devices").await;
        assert!(
            listed
                .iter()
                .any(|row| row["kind"] == "tilo.devices" && row["path"].is_string()),
            "the devices' app lists their record: {listed:?}"
        );
        let devices = fields(&agent, "so.tilo.devices/devices").await;
        assert!(
            devices.get("devices").is_some_and(Value::is_object),
            "the devices read: {devices}"
        );
        // The person's workspaces, a record of their own workspace: nothing yet where no
        // workspace was added to the list.
        let workspaces = fields(&agent, &workspaces).await;
        assert!(
            workspaces.is_null()
                || workspaces
                    .as_object()
                    .is_some_and(|read| read.is_empty() || read.contains_key("workspaces")),
            "the person's workspaces read: {workspaces}"
        );
        let _ = writeln!(read, "workspaces: {workspaces}");
        // The person's accounts, where the migration reads them: Settings answers their actions,
        // and their record lists its read beside them. An account kept for the person, as a
        // sign-in keeps one, is in what the migration reads back.
        let account: accounts::Account = serde_json::from_value(json!({
            "id": "work-mail",
            "type_id": "email",
            "display_name": "Work mail",
            "config": {},
            "enabled": true,
            "tint": 3,
        }))
        .expect("an account");
        let daemon = host.daemon();
        tilo_person_services::PersonServices::of(daemon.workspaces())
            .keep_workspace_account((host.workspace(), host.caller().acting(), None), &account)
            .await
            .expect("the person's account is kept");
        let accounts = fields(&agent, &accounts).await;
        let _ = writeln!(read, "accounts: {accounts}");
        let kept = accounts::person::AccountList::from_readable(&accounts)
            .unwrap_or_else(|why| panic!("the accounts read as the migration takes them: {why}"));
        assert!(
            kept.account("work-mail")
                .is_some_and(|account| account.display_name == "Work mail"),
            "the saved account is read back: {accounts}"
        );
        // The workspace's people: every member reads them, as the record's own read decides.
        let members = fields(&agent, "tilo.workspace/members").await;
        let people = members
            .get("people")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("the people read: {members}"));
        assert!(
            people
                .iter()
                .any(|member| member.to_string().contains(person)),
            "the person is among the people: {members}"
        );
        // The workspace's invocations: the whole page, and one by its id.
        let page = fields(&agent, "tilo.invocations/workspace").await;
        let items = page
            .get("items")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("the invocations read: {page}"));
        let _ = writeln!(read, "invocations listed: {}", items.len());
        let one = items
            .iter()
            .find_map(|item| item["id"].as_str())
            .filter(|id| !id.is_empty())
            .unwrap_or_else(|| panic!("an invocation names its id: {page}"));
        let invocation = fields(&agent, &format!("tilo.invocations/workspace/{one}")).await;
        assert!(
            invocation.get("status").is_some(),
            "one invocation reads: {invocation}"
        );
        // The keys the workspace admitted, each a record of its own.
        let _key = host.key("Records reader");
        let grants = rows(&agent, "tilo.grants").await;
        let _ = writeln!(read, "grants listed: {}", grants.len());
        let grant = grants
            .first()
            .and_then(|row| row["path"].as_str())
            .unwrap_or_else(|| panic!("a grant is listed: {grants:?}"));
        let grant = fields(&agent, grant).await;
        assert!(grant.get("id").is_some(), "one grant reads: {grant}");
        eprintln!("{read}");
    });
}

/// The commands a person runs on their own computer read the same records: `tilo device ls`
/// lists this computer among their devices, and `tilo invocations` the workspace's runs, the
/// call the person just made among them.
#[test]
fn the_persons_commands_read_their_devices_and_their_workspaces_runs() {
    let computer = host::Second::founded("Ada", &[CHAT_PACKAGE], &[]);
    let workspace = computer.workspace.clone();
    let said = |args: &[&str]| {
        let output = computer.run(args);
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        assert!(
            output.status.success(),
            "tilo {}: {stdout}{}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr)
        );
        eprintln!("$ tilo {}\n{stdout}", args.join(" "));
        stdout
    };
    let devices = said(&["device", "ls", "--json"]);
    let devices: Value = serde_json::from_str(devices.trim())
        .unwrap_or_else(|why| panic!("tilo device ls --json: {why}: {devices}"));
    assert!(
        devices
            .as_array()
            .is_some_and(|listed| listed.iter().any(|device| device["this"] == true)),
        "tilo device ls names this computer: {devices}"
    );
    said(&["device", "ls"]);
    computer.do_in("so.tilo.chat#new_channel", &["--in-person", "name=Runs"]);
    let listed = said(&["invocations", "-w", &workspace]);
    assert!(
        listed.contains("newest first") && listed.contains("new_channel"),
        "tilo invocations lists the person's call: {listed}"
    );
    // The reads the commands made are answered, so none of them reads on as running.
    assert!(
        !listed.contains(" running by "),
        "every read the commands made ended: {listed}"
    );
}
