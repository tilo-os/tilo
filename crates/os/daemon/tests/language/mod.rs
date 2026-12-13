//! The language runtime the daemon's program mounts, driven as the program mounts it.

#[allow(
    dead_code,
    reason = "shared language test helpers used across split test binaries"
)]
mod agent_fixture;
#[allow(
    dead_code,
    reason = "shared language test helpers used across split test binaries"
)]
mod files_support;
#[allow(
    dead_code,
    reason = "shared language test helpers used across split test binaries"
)]
mod host;
#[allow(
    dead_code,
    reason = "shared language test helpers used across split test binaries"
)]
mod support;

#[allow(
    unused_imports,
    reason = "re-exported for submodules of this split test binary"
)]
pub(crate) use support::*;

#[path = "host/app_actions.rs"]
mod host_app_actions;
#[path = "host/messages_for_agents.rs"]
mod host_messages_for_agents;

mod api_hosted;
mod api_key;
mod api_workspaces;
mod app_views;
mod approved_checks;
mod chat;
mod customer_workspaces;
mod desktop_page;
mod files_collab;
mod files_content;
mod files_paths;
mod hosted_agent_terminal;
mod hosted_turns;
mod hosted_web_call;
mod in_person;
mod invocations;
mod keeping_pages;
mod record_directory;
mod resource_arguments;
mod shell_link;
mod start_budget;
mod throughput;
mod workspace_list;
mod workspace_members;
