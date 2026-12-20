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

mod activity;
mod asking_effects;
mod canvas;
mod chat_calls;
mod chat_owed;
mod common;
mod composer;
mod discord;
mod discord_view;
mod engines;
mod example_counter;
mod example_data_table;
mod example_shared_checklist;
mod feedback_picker;
mod feeds;
mod fixtures;
mod gallery;
mod git_client;
mod levels;
mod library;
mod links;
mod menu_routes;
mod migration_review;
mod naming;
mod note_import;
mod notes_checklist;
mod open_refused;
mod opens_page;
mod platform_packages;
mod publisher;
mod range_loops;
mod rich_text;
mod settings_accessibility;
mod settings_accounts;
mod settings_mobile;
mod settings_notifications;
mod settings_panes;
mod settings_place_link;
mod settings_speakers;
mod settings_themes;
mod settings_users;
mod settings_vpn;
mod settings_workspace;
mod shell_launchpad;
mod snippets;
mod speed_test;
mod terminal;
mod totp;
mod triggers;
mod weather;
mod window_refused;
