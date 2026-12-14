//! Factual, non-secret summary of a person's live external connections on this server.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::Path;
use std::time::Duration;

use accounts::vault_items::ItemKind;
use tilo_actions::remote::asking::{ActionName, Asked, Thing};
use tilo_workspace_records::connections as workspace_connections;

use crate::connections::{self, Calling};
use crate::{PersonServices, VaultAt};

const MAX_VAULT_SERVICES: usize = 24;

fn mcp_always_call_scope(
    workspace: &str,
    agent: &str,
    connection: &str,
    (command, digest): (&str, &str),
) -> Asked {
    Asked {
        workspace: workspace.to_owned(),
        agent: agent.to_owned(),
        action: ActionName {
            provider: workspace_connections::PROVIDER.to_owned(),
            kind: workspace_connections::COMMAND_KIND.to_owned(),
            action: workspace_connections::CALL.to_owned(),
        },
        on: Some(Thing {
            document: String::new(),
            resource: format!(
                "{connection}/{}",
                workspace_connections::command_resource(command, digest)
            ),
        }),
    }
}

/// Upper bound for a background pass, including failed calls. Leave one fifth of the
/// shared minute for foreground requests. The connection limiter still decides every call.
pub const DISTILL_MCP_BUDGET: usize = connections::ASKS_A_MINUTE * 4 / 5;

/// Read-only MCP tool descriptor verified to have standing `Always` background permission.
#[derive(Clone, Debug)]
pub struct StandingMcpTool {
    pub name: String,
    pub description: String,
    pub schema: serde_json::Value,
}

/// Connected Ready MCP server with its standing-permitted read-only tools for background sweeps.
#[derive(Clone, Debug)]
pub struct StandingMcpServer {
    pub id: String,
    pub slug: String,
    pub name: String,
    pub tools: Vec<StandingMcpTool>,
}

impl StandingMcpServer {
    /// Reads the service can answer before the model has supplied any arguments.
    /// These go through the same live permission check as every later, planned read.
    pub fn initial_reads(&self) -> Vec<(&str, serde_json::Map<String, serde_json::Value>)> {
        let mut candidates = self
            .tools
            .iter()
            .filter_map(|tool| {
                safe_distill_mcp_arguments(&tool.name, &tool.schema)
                    .map(|args| (tool.name.as_str(), args))
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|(name, _)| (mcp_command_priority(name), *name));
        candidates
    }
}

fn server_slug(name: &str, address: &str) -> String {
    let raw = if name.trim().is_empty() {
        address
    } else {
        name
    };
    let mut slug = String::new();
    let mut prev_dash = true;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash {
            slug.push('-');
            prev_dash = true;
        }
    }
    let trimmed = slug.trim_matches('-');
    if trimmed.is_empty() {
        "mcp".to_owned()
    } else {
        trimmed.chars().take(28).collect()
    }
}

/// Summary of a person's live mail, calendar, MCP, and vault services (never secrets).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LiveConnectionsSummary {
    pub mail_accounts: Vec<String>,
    pub calendar_accounts: Vec<String>,
    pub mcp_ready: Vec<String>,
    pub mcp_pending: Vec<String>,
    pub vault_services: Vec<String>,
}

impl LiveConnectionsSummary {
    /// Format this summary for injection into an assistant turn prompt.
    #[must_use]
    pub fn format_for_turn(&self) -> String {
        let join_or = |v: &[String], empty: &str| {
            if v.is_empty() {
                empty.to_owned()
            } else {
                v.join(", ")
            }
        };
        let mail = join_or(
            &self.mail_accounts,
            "none (0 connected — any emails in Mac context are only a periodic static snapshot, NOT live inbox access)",
        );
        let calendars = join_or(
            &self.calendar_accounts,
            "none (0 connected — any calendar events in Mac context are only a periodic static snapshot, NOT live calendar sync)",
        );
        let mcps = join_or(&self.mcp_ready, "none (0 connected)");
        let mut out = format!(
            "Live connections right now:\n- Live Mail accounts: {mail}\n- Live Calendar accounts: {calendars}\n- Connected MCP tools (ready): {mcps}"
        );
        if !self.mcp_pending.is_empty() {
            let _ = write!(
                out,
                "\n- MCP tools awaiting sign-in or attention: {}",
                self.mcp_pending.join(", ")
            );
        }
        if !self.vault_services.is_empty() {
            let _ = write!(
                out,
                "\n- Vault API keys & developer credentials (use via `tilo.vault/vault#web-call` or coding agent `$TILO_EGRESS_URL`): {}",
                self.vault_services.join("; ")
            );
        }
        out
    }
}

fn format_account_entry(account: &accounts::Account) -> String {
    let id = account.id.to_string();
    let name = account.display_name.trim();
    if name.is_empty() || name == id {
        id
    } else {
        format!("{name} (id: {id})")
    }
}

fn collect_mcp_connections(
    root: &Path,
    seen: &mut BTreeSet<String>,
    mcp_ready: &mut Vec<String>,
    mcp_pending: &mut Vec<String>,
) {
    let Ok(listed) = connections::list(root) else {
        return;
    };
    for conn in listed.connections {
        if !seen.insert(conn.id.clone()) {
            continue;
        }
        let name = if conn.name.trim().is_empty() {
            &conn.address
        } else {
            &conn.name
        };
        if conn.state == workspace_connections::State::Ready {
            let mut entry = format!("{name} (id: {})", conn.id);
            if !conn.commands.is_empty() {
                let cmds: Vec<&str> = conn
                    .commands
                    .iter()
                    .take(8)
                    .map(|c| c.name.as_str())
                    .collect();
                let more = if conn.commands.len() > 8 { ", …" } else { "" };
                let _ = write!(entry, " [commands: {}{more}]", cmds.join(", "));
            }
            mcp_ready.push(entry);
        } else {
            mcp_pending.push(format!("{name} (id: {})", conn.id));
        }
    }
}

impl PersonServices {
    /// Summarize `person`'s live mail, calendar, MCP, and vault connections.
    pub async fn person_live_connections_summary(
        &self,
        person: &[u8; 32],
        workspace: Option<&str>,
    ) -> LiveConnectionsSummary {
        let person_root = self.person_settings_root(person);
        let mut mail_accounts = Vec::new();
        let mut calendar_accounts = Vec::new();

        if let Some(ws) = workspace
            && let Ok(held) = self.workspace_accounts(ws).await
        {
            for account in held.all() {
                if account.type_id.as_str() == accounts::email::TYPE_ID {
                    if accounts::email::password_item(&account.config).is_some() {
                        mail_accounts.push(format_account_entry(&account));
                    }
                } else if account.type_id.as_str() == accounts::calendar::TYPE_ID {
                    calendar_accounts.push(format_account_entry(&account));
                }
            }
        }

        let (mut seen, mut mcp_ready, mut mcp_pending) = (BTreeSet::new(), Vec::new(), Vec::new());
        if let Some(ws) = workspace {
            collect_mcp_connections(
                &self.workspace_root(ws),
                &mut seen,
                &mut mcp_ready,
                &mut mcp_pending,
            );
        }
        collect_mcp_connections(&person_root, &mut seen, &mut mcp_ready, &mut mcp_pending);

        let vault_services = if let Some(ws) = workspace {
            summarize_vault_services(&self.workspace_root(ws), self.vault_at(ws)).await
        } else {
            Vec::new()
        };

        LiveConnectionsSummary {
            mail_accounts,
            calendar_accounts,
            mcp_ready,
            mcp_pending,
            vault_services,
        }
    }

    /// List connected Ready MCP servers and ONLY their read-only tools that already hold standing
    /// `Always` background permission for `agent_id`, so multi-hop distillation sweeps never
    /// weaken or bypass capability grants.
    #[must_use]
    pub fn list_standing_read_only_mcp_servers(
        &self,
        person: &[u8; 32],
        workspace: &str,
        agent_id: &str,
    ) -> Vec<StandingMcpServer> {
        let ws_root = self.workspace_root(workspace);
        let Ok(listed) = connections::list(&ws_root) else {
            return Vec::new();
        };
        let reach = self.connections_reach();
        let mut used_slugs = BTreeSet::new();
        let mut servers = Vec::new();
        for conn in listed
            .connections
            .into_iter()
            .filter(|c| c.state == workspace_connections::State::Ready)
        {
            let mut tools = Vec::new();
            for cmd in &conn.commands {
                if !eligible_background_read(cmd) {
                    continue;
                }
                let Ok(found) = connections::callable(&ws_root, &reach, &conn.id, &cmd.name) else {
                    continue;
                };
                if found.asks
                    || self
                        .stands(
                            person,
                            &mcp_always_call_scope(
                                workspace,
                                agent_id,
                                &conn.id,
                                (&cmd.name, &found.digest),
                            ),
                        )
                        .is_none()
                {
                    continue;
                }
                tools.push(StandingMcpTool {
                    name: cmd.name.clone(),
                    description: cmd.description.clone(),
                    schema: cmd.schema.clone(),
                });
            }
            if tools.is_empty() {
                continue;
            }
            let base = server_slug(&conn.name, &conn.address);
            let mut slug = base.clone();
            let mut idx = 2_u32;
            while !used_slugs.insert(slug.clone()) {
                slug = format!("{base}-{idx}");
                idx = idx.saturating_add(1);
            }
            let name = if conn.name.trim().is_empty() {
                conn.address.clone()
            } else {
                conn.name.clone()
            };
            servers.push(StandingMcpServer {
                id: conn.id,
                slug,
                name,
                tools,
            });
        }
        servers
    }

    /// Execute one read-only MCP command strictly verified against standing `Always` permission.
    pub async fn call_standing_read_only_mcp_tool(
        &self,
        person: &[u8; 32],
        workspace: &str,
        agent_id: &str,
        agent_name: &str,
        connection_id: &str,
        command: &str,
        arguments: serde_json::Map<String, serde_json::Value>,
    ) -> Result<String, String> {
        let ws_root = self.workspace_root(workspace);
        let reach = self.connections_reach();
        let listed = connections::list(&ws_root)?;
        let conn = listed
            .connections
            .into_iter()
            .find(|c| c.id == connection_id && c.state == workspace_connections::State::Ready)
            .ok_or_else(|| "MCP connection is not ready".to_owned())?;
        let cmd = conn
            .commands
            .iter()
            .find(|c| c.name == command)
            .ok_or_else(|| "MCP command not found".to_owned())?;
        if !eligible_background_read(cmd) {
            return Err("The tool is no longer an approved read-only command".to_owned());
        }
        let found = connections::callable(&ws_root, &reach, connection_id, command)?;
        if found.asks {
            return Err("The tool requires approval".to_owned());
        }
        let perm = self
            .stands(
                person,
                &mcp_always_call_scope(
                    workspace,
                    agent_id,
                    connection_id,
                    (command, &found.digest),
                ),
            )
            .ok_or_else(|| "standing background permission not granted".to_owned())?;
        let asker = self.acting_or_own(None);
        let vault = self.vault_for(workspace, &asker);
        let allowed = Calling::Allowed {
            by: agent_name,
            leave: workspace_connections::Leave::Always,
            digest: &found.digest,
        };
        let call = workspace_connections::Call {
            connection: connection_id.to_owned(),
            command: command.to_owned(),
            arguments,
        };
        let called = tokio::time::timeout(
            Duration::from_secs(10),
            connections::call((&ws_root, vault), &reach, allowed, call),
        )
        .await
        .map_err(|_| "MCP call timed out".to_owned())??;
        self.permission_used(person, &perm);
        if called.is_error {
            return Err(extract_mcp_called_preview(&called, 400));
        }
        Ok(extract_mcp_called_preview(&called, 7_500))
    }
}

fn normalize_text(raw: &str) -> String {
    crate::person_device_context::open_loops::normalize_single_line(raw)
}

#[must_use]
pub fn normalize_mail_thread_subject(raw: &str) -> String {
    let mut s = raw.trim().to_ascii_lowercase();
    while let Some(rest) = ["re:", "aw:", "fwd:", "fw:", "wg:", "sv:", "tr:", "rv:"]
        .iter()
        .find_map(|p| s.strip_prefix(p))
    {
        s = rest.trim_start().to_owned();
    }
    s
}

fn mcp_command_priority(name: &str) -> u8 {
    let l = name.to_ascii_lowercase();
    let has = |ks: &[&str]| ks.iter().any(|k| l.contains(k));
    if has(&[
        "blocker", "overdue", "urgent", "incident", "alert", "failing", "mention", "unread",
        "inbox",
    ]) {
        0
    } else if has(&[
        "pull_request",
        "prs",
        "issue",
        "task",
        "ticket",
        "deal",
        "pipeline",
        "invoice",
        "subscription",
        "milestone",
        "cycle",
        "sprint",
    ]) {
        1
    } else if has(&[
        "meeting",
        "event",
        "calendar",
        "project",
        "roadmap",
        "goal",
        "okr",
        "doc",
        "page",
        "note",
        "channel",
        "conversation",
    ]) {
        2
    } else {
        3
    }
}

fn eligible_background_read(command: &workspace_connections::Command) -> bool {
    command.read_only && !command.asks && !command.changed
}

fn safe_distill_mcp_arguments(
    name: &str,
    schema: &serde_json::Value,
) -> Option<serde_json::Map<String, serde_json::Value>> {
    const TOKENS: &[&str] = &[
        "list",
        "get_my",
        "my_",
        "recent",
        "unread",
        "inbox",
        "notification",
        "issue",
        "task",
        "ticket",
        "meeting",
        "pull_request",
        "prs",
        "status",
        "channel",
        "conversation",
        "mention",
        "project",
        "milestone",
        "cycle",
        "sprint",
        "roadmap",
        "deal",
        "pipeline",
        "customer",
        "invoice",
        "subscription",
        "incident",
        "alert",
        "doc",
        "page",
        "note",
        "board",
        "repo",
    ];
    let lower = name.to_ascii_lowercase();
    if !TOKENS.iter().any(|tok| lower.contains(tok)) {
        return None;
    }
    let props = schema
        .get("properties")
        .and_then(serde_json::Value::as_object);
    let required: Vec<&str> = schema
        .get("required")
        .and_then(serde_json::Value::as_array)
        .map(|arr| arr.iter().filter_map(serde_json::Value::as_str).collect())
        .unwrap_or_default();
    let mut args = serde_json::Map::new();
    for req in &required {
        let key = req.to_ascii_lowercase();
        let ty = props
            .and_then(|p| p.get(*req))
            .and_then(|v| v.get("type"))
            .and_then(serde_json::Value::as_str);
        let val = if [
            "limit",
            "per_page",
            "page_size",
            "max_results",
            "first",
            "count",
        ]
        .contains(&key.as_str())
        {
            serde_json::json!(15)
        } else if ["state", "status"].contains(&key.as_str()) && ty != Some("integer") {
            serde_json::json!("open")
        } else if ["include_archived", "archived"].contains(&key.as_str()) && ty == Some("boolean")
        {
            serde_json::json!(false)
        } else {
            return None;
        };
        args.insert((*req).to_owned(), val);
    }
    for (k, v) in props.into_iter().flatten() {
        if args.contains_key(k) {
            continue;
        }
        let (kl, ty) = (
            k.to_ascii_lowercase(),
            v.get("type").and_then(serde_json::Value::as_str),
        );
        if ["limit", "per_page", "page_size", "max_results", "first"].contains(&kl.as_str())
            && matches!(ty, Some("integer" | "number") | None)
        {
            args.insert(k.clone(), serde_json::json!(15));
        } else if kl == "state"
            && ["issue", "pull_request", "prs"]
                .iter()
                .any(|t| lower.contains(t))
            && matches!(ty, Some("string") | None)
        {
            args.insert(k.clone(), serde_json::json!("open"));
        }
    }
    Some(args)
}

fn extract_mcp_called_preview(called: &workspace_connections::Called, max_chars: usize) -> String {
    let mut parts: Vec<String> = called
        .content
        .iter()
        .filter_map(|i| {
            i.get("text")
                .and_then(serde_json::Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        })
        .collect();
    if parts.is_empty()
        && let Some(s) = &called.structured
        && let Ok(raw) = serde_json::to_string(s)
    {
        parts.push(raw);
    }
    normalize_text(&parts.join(" | "))
        .chars()
        .take(max_chars)
        .collect()
}

pub(crate) async fn summarize_vault_services(root: &Path, vault: VaultAt<'_>) -> Vec<String> {
    let mcp_owned = crate::connections::owned_vault_entry_ids(root);
    let Ok(entries) = vault
        .changing(|vault| {
            let (mut entries, mut total) = (Vec::new(), 0_usize);
            for fact in vault.facts() {
                if mcp_owned.contains(fact.id.as_str()) {
                    continue;
                }
                let places: Vec<&str> = fact
                    .places
                    .iter()
                    .map(accounts::vault_items::Place::as_str)
                    .collect();
                let is_http = places
                    .iter()
                    .any(|p| p.starts_with("https://") || p.starts_with("http://"));
                let tag = match fact.kind {
                    ItemKind::Key if is_http => {
                        let how = vault
                            .key_in(&fact.id)
                            .map(|h| h.to_string())
                            .unwrap_or_default();
                        if how.is_empty() || how == "bearer" {
                            "key".to_owned()
                        } else {
                            format!("key/{how}")
                        }
                    }
                    ItemKind::Login if is_http => "login".to_owned(),
                    ItemKind::SshKey if places.iter().any(|p| p.starts_with("ssh://")) => {
                        "ssh-key".to_owned()
                    }
                    _ => continue,
                };
                total = total.saturating_add(1);
                if entries.len() < MAX_VAULT_SERVICES {
                    let shown: Vec<&str> = places.iter().take(3).copied().collect();
                    let suffix = if places.len() > 3 { ", …" } else { "" };
                    entries.push(format!(
                        "{tag} vault.item:{} -> {}{suffix}",
                        fact.id.as_str(),
                        shown.join(", ")
                    ));
                }
            }
            let extra = total.saturating_sub(entries.len());
            if extra > 0 {
                entries.push(format!("+{extra} more in vault"));
            }
            Ok(entries)
        })
        .await
    else {
        return Vec::new();
    };
    entries
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "in a test these are assertions")]

    use std::sync::Mutex;

    use accounts::vault_items::{ItemKind, KeyIn, NewItem, Place, VaultItems};

    use super::*;

    #[tokio::test]
    async fn summarize_vault_services_surfaces_non_secret_api_git_and_ssh_items() {
        let root = tempfile::tempdir().unwrap();
        let vault_store = Mutex::new(VaultItems::default());
        let (api, hdr, login, ssh) = {
            let mut vault = vault_store.lock().unwrap();
            let api = vault
                .add(NewItem::new(
                    ItemKind::Key,
                    vec![Place::parse("https://code.tilo.so").unwrap()],
                    String::new(),
                    "forgejo-super-secret-token-value-123456".into(),
                ))
                .unwrap();
            let hdr = vault
                .add_key(
                    NewItem::new(
                        ItemKind::Key,
                        vec![Place::parse("https://api.custom.example").unwrap()],
                        String::new(),
                        "custom-header-secret-0123456789".into(),
                    ),
                    &KeyIn::parse("header:X-Api-Key").unwrap(),
                )
                .unwrap();
            let login = vault
                .add(NewItem::new(
                    ItemKind::Login,
                    vec![Place::parse("https://gitlab.example.com").unwrap()],
                    "alice".into(),
                    "secret-git-789".into(),
                ))
                .unwrap();
            let ssh = vault
                .add(NewItem::new(
                    ItemKind::SshKey,
                    vec![Place::parse("ssh://code.tilo.so:22").unwrap()],
                    String::new(),
                    "-----BEGIN OPENSSH PRIVATE KEY-----\nx\n-----END OPENSSH PRIVATE KEY-----\n"
                        .into(),
                ))
                .unwrap();
            drop(vault);
            (api, hdr, login, ssh)
        };

        let summary = LiveConnectionsSummary {
            vault_services: summarize_vault_services(root.path(), VaultAt::Local(&vault_store))
                .await,
            ..LiveConnectionsSummary::default()
        }
        .format_for_turn();
        for expected in [
            format!("key vault.item:{} -> https://code.tilo.so", api.id.as_str()),
            format!(
                "key/header:X-Api-Key vault.item:{} -> https://api.custom.example",
                hdr.id.as_str()
            ),
            format!(
                "login vault.item:{} -> https://gitlab.example.com",
                login.id.as_str()
            ),
            format!(
                "ssh-key vault.item:{} -> ssh://code.tilo.so:22",
                ssh.id.as_str()
            ),
        ] {
            assert!(summary.contains(&expected), "{summary}");
        }
        assert!(!summary.contains("secret-") && !summary.contains("alice"));
    }

    #[tokio::test]
    async fn background_reads_recheck_the_grant_after_planning() {
        use crate::asking::Allowing;
        use crate::connections::stand_in::StandIn;
        use crate::fixtures::{hosted, hosting_device, test_host};
        use tilo_actions::remote::asking::Words;

        let dir = tempfile::tempdir().unwrap();
        let (key, owner) = hosting_device();
        let host = test_host(dir.path(), &key, &owner).await;
        let services = PersonServices::of(host.workspaces());
        services.call_private_model_addresses(true);
        let (workspace, _, _) = hosted(host.workspaces()).await;
        let root = services.workspace_root(&workspace);
        let person = &owner.user_public_key;
        let service = StandIn::start("plain");
        let reach = services.connections_reach();
        let conn = connections::add(&root, &reach, &service.address())
            .await
            .unwrap();
        let listed =
            |agent: &str| services.list_standing_read_only_mcp_servers(person, &workspace, agent);
        assert!(
            listed("scout").is_empty(),
            "connection alone grants no background reads"
        );

        let tool = "find_trees";
        let command = connections::callable(&root, &reach, &conn.id, tool).unwrap();
        let permit = services
            .let_always(
                person,
                Allowing {
                    scope: mcp_always_call_scope(
                        &workspace,
                        "scout",
                        &conn.id,
                        (tool, &command.digest),
                    ),
                    name: "Scout".into(),
                    words: Words::default(),
                    asked_by: None,
                },
            )
            .unwrap();
        let authorized = listed("scout");
        assert_eq!(authorized.len(), 1);
        assert_eq!(authorized[0].tools.len(), 1);
        assert_eq!(authorized[0].tools[0].name, tool);
        assert!(listed("other-worker").is_empty());
        let ask = || {
            services.call_standing_read_only_mcp_tool(
                person,
                &workspace,
                "scout",
                "Scout",
                &conn.id,
                tool,
                serde_json::Map::from_iter([("orchard".to_owned(), serde_json::json!("garden"))]),
            )
        };
        assert!(ask().await.unwrap().contains("3 trees"));
        assert!(!service.seen().is_empty());
        assert!(services.take_back_permission(person, &permit.id).unwrap());
        // The planner still holds its first catalogue and asks the same read again.
        assert!(ask().await.is_err());
        assert!(
            service.seen().is_empty(),
            "a withdrawn read cannot reach the service"
        );
        assert!(listed("scout").is_empty());
    }

    #[test]
    fn mcp_distill_filter_enforces_read_only_priority_and_safe_defaults() {
        let schema = serde_json::json!({
            "type": "object",
            "required": ["state"],
            "properties": { "state": { "type": "string" }, "per_page": { "type": "integer" } }
        });
        let mut command = workspace_connections::Command {
            name: "list_issues".into(),
            title: None,
            description: String::new(),
            read_only: false,
            asks: false,
            changed: false,
            schema,
        };
        assert!(!eligible_background_read(&command));
        command.read_only = true;
        command.changed = true;
        assert!(!eligible_background_read(&command));
        command.changed = false;
        command.asks = true;
        assert!(!eligible_background_read(&command));
        command.asks = false;
        assert!(eligible_background_read(&command));
        let args =
            safe_distill_mcp_arguments(&command.name, &command.schema).expect("safe defaults");
        assert_eq!(args.get("state"), Some(&serde_json::json!("open")));
        assert_eq!(args.get("per_page"), Some(&serde_json::json!(15)));
        let unsafe_req = serde_json::json!({ "required": ["repository_id"], "properties": { "repository_id": { "type": "string" } } });
        assert!(safe_distill_mcp_arguments("list_issues", &unsafe_req).is_none());
        assert!(
            mcp_command_priority("list_overdue_blockers")
                < mcp_command_priority("list_pull_requests")
        );
        assert!(mcp_command_priority("list_pull_requests") < mcp_command_priority("list_projects"));
        assert_eq!(
            normalize_mail_thread_subject("Re: AW: Fwd: Contract Q4"),
            "contract q4"
        );
    }
}
