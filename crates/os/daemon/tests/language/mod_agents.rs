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

mod account_keys;
mod agent_keys;
mod agent_member;
mod agent_models;
mod agent_windows;
mod api_admin;
mod api_beside_import;
mod api_records;
mod app_records_tests;
mod daemon_flows;
mod declared_kinds_tests;
mod device_key;
mod device_speakers;
mod device_vpn_tunnel;
mod founded_apps_tests;
mod hosted_mail_accounts;
mod install_on_open;
mod moderation_history_tests;
mod resource_writes_tests;
mod search;
mod served_notices_tests;
#[cfg(target_os = "linux")]
mod shell_runtime;
mod store_lane_tests;
#[cfg(target_os = "linux")]
mod terminal_streams;
mod triggers_tests;
mod wakeups_tests;
