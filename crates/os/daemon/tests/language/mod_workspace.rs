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

mod agent_machine;
mod agent_on_device;
mod agent_presence;
mod agent_scheduling;
mod agent_terminal;
mod api_model_asks;
#[cfg(target_os = "linux")]
mod backup_drives;
mod calendar_bridge_tests;
mod device_carry;
mod device_writes;
mod disk_unlock_tests;
mod files_views;
mod first_device;
mod guests;
mod hosted_own_agent_tests;
mod hosted_terminal_fresh_tab;
mod import_rate;
mod joining;
mod mail_bridge_tests;
mod migrate_disk;
mod migrate_engine;
mod migrate_walk;
mod migrate_window;
mod nearby_send;
mod own_agent_tests;
mod passwords_vault;
mod provided;
mod record_roots_tests;
mod refresh_reads;
mod shared_workspace;
mod task_work_tests;
mod tracker;
mod workspace_records;
