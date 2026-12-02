//! The platform integration without a window: the resources of tilolang apps in the device's
//! store, the published surface, and replicas of one workspace running the real compiled
//! packages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code,
    unused_imports,
    clippy::needless_pass_by_value,
    reason = "test assertions"
)]

mod agent_queries;
mod api_tester;
mod apps;
mod calendar_export;
mod calendar_page_draws;
mod chat_system;
mod chip_design;
mod common;
mod console;
mod contacts_export;
mod counter;
mod db_client_search;
mod environments_reading;
mod example_background_task;
mod example_bound_controls;
mod example_localized;
mod example_rust_tally;
#[path = "support/export_probe.rs"]
mod export_probe;
mod file_picker;
mod fixtures;
mod headings;
mod inline_views;
mod job_handlers;
mod mail_export;
mod make_from;
mod maps;
mod messages;
mod opened;
mod outcomes;
mod passwords_vault;
mod pdf;
mod poker;
mod policy;
mod print_centre;
mod publication;
mod read;
mod remote_drive;
mod rust_actions;
mod scenarios;
mod set_search;
mod settings_billing;
mod settings_input_tablets;
mod settings_permissions;
mod settings_server;
mod shortcuts_parity;
mod task;
mod task_api;
mod text_key;
mod unions;
mod video_editor;
mod vision;
mod windows_apps;
mod words;
