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

mod action_ids;
mod app_prefs;
mod atomic;
mod backups_sheet;
mod board_lists;
mod chat;
mod chat_agents;
mod chat_emoji;
mod cleanup;
mod common;
mod discussion;
mod done_days;
mod effects;
mod example_graph_screens;
mod example_tree_browser;
mod example_virtual_list;
mod fixtures;
mod hex_editor;
mod legibility;
mod logs;
mod mail_files;
mod mail_recipients;
mod marks;
mod may_read;
mod notebook_order;
mod notes;
mod reflection;
mod seed;
mod settings_about;
mod settings_devices;
mod settings_displays;
mod settings_input;
mod settings_network;
mod settings_shell;
mod std_lib;
mod suggest;
mod surface;
mod tasks;
mod tasks_devices;
mod tasks_features;
mod tasks_menu;
mod tasks_number;
mod tasks_places;
mod tasks_settles;
mod tasks_time;
mod tasks_today;
mod upgrade;
mod workspace_members;
mod written_views;
