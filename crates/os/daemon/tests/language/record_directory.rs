#![allow(
    clippy::arithmetic_side_effects,
    clippy::too_many_lines,
    clippy::future_not_send,
    reason = "one scenario in order, on a fixture that is not sent between tasks"
)]
//! The records a workspace keeps itself, read and listed through the one walk that reads every
//! app's resources: a device's own record, its shell's tab groups, the person's list of their
//! workspaces and their accounts, their keys, the workspace's people and its invocations. Each is
//! a resource of its app's tree at the path `tilo_read` takes it at, so the CLI, the migration
//! and an agent reach them as they reach any resource.

use std::fmt::Write as _;

use serde_json::{Value, json};

use crate::language::host;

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
        collab_types::workspace_document_id(accounts::person::AccountList::kind())
    );
    host::run(|host| async move {
        let agent = host.agent();
        let person = host.person();
        let mut read = String::new();

        // A device's own record: the devices, their names and what each keeps.
        let devices = fields(&agent, "so.tilo.devices/devices").await;
        assert!(
            devices.get("devices").is_some_and(Value::is_object),
            "a device's own record reads: {devices}"
        );
        // The shell's tab groups and the person's workspaces are records of the person's own
        // workspace, each a resource of its app's tree.
        let tabs = fields(&agent, "so.tilo.shell/tab-groups").await;
        assert!(tabs.is_object(), "the shell's tab groups read: {tabs}");
        let workspaces = fields(&agent, "so.tilo.identity/identity.workspaces").await;
        assert!(
            workspaces.get("workspaces").is_some_and(Value::is_array),
            "the person's workspaces read: {workspaces}"
        );
        // The person's accounts, where the migration reads them.
        let accounts = fields(&agent, &accounts).await;
        assert!(
            accounts.get("accounts").is_some(),
            "the accounts read: {accounts}"
        );
        // The workspace's people: every member reads them, as the record's own read decides.
        let members = fields(&agent, "tilo.workspace/workspace/members").await;
        let people = members
            .get("people")
            .and_then(Value::as_array)
            .unwrap_or_else(|| panic!("the people read: {members}"));
        assert!(
            people
                .iter()
                .any(|member| member.to_string().contains(&person)),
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
        let invocation = fields(&agent, &format!("tilo.invocations/{one}")).await;
        assert!(
            invocation.get("status").is_some(),
            "one invocation reads: {invocation}"
        );
        // The keys the workspace admitted, each a record of its own.
        let grants = rows(&agent, "tilo.grants").await;
        let grant = grants
            .first()
            .and_then(|row| row["path"].as_str())
            .unwrap_or_else(|| panic!("a grant is listed: {grants:?}"));
        let grant = fields(&agent, grant).await;
        assert!(grant.get("id").is_some(), "one grant reads: {grant}");
        // Each is listed by its app, at the path that reads it.
        for (app, record) in [
            ("so.tilo.devices", "devices"),
            ("so.tilo.shell", "tab-groups"),
            ("so.tilo.identity", "identity.workspaces"),
        ] {
            let listed = rows(&agent, app).await;
            assert!(
                listed.iter().any(|row| row["path"]
                    .as_str()
                    .is_some_and(|path| path == format!("{app}/{record}"))),
                "{app} lists {record}: {listed:?}"
            );
        }
        eprintln!("{read}");
    });
}
