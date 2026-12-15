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

mod asking_at_press;
mod asking_at_press_shot;
mod asking_form;
mod assistant;
mod browser;
mod bundle;
mod calculator;
mod calendar_agents;
mod camera;
mod chat_liveshare;
mod chat_members;
mod chat_persona_shot;
mod chat_small;
mod common;
mod containers;
mod db_client_statements;
mod device_roots;
mod example_qr_code;
mod firewall;
mod fixtures;
mod foreign;
mod history_values;
mod launcher_search;
mod launcher_view;
mod layers;
mod library_hits;
mod listing_waits;
mod lock_screen;
mod mail_sample_waits;
mod menu_template;
mod migrations;
mod notice;
mod notices;
mod pending_writes;
mod photos;
mod private_window;
mod quick_network;
mod quick_states_shot;
mod reach;
mod relatives;
mod remote;
mod resource_store;
mod retired_fields;
mod scratchpad;
mod settings_sound;
mod settings_storage;
mod sheets;
mod shell_display_sheet;
mod shell_displays_shot;
mod shell_magnify_shot;
mod shell_menus;
mod shell_power_hold;
mod shell_settles;
mod shell_staged;
mod shell_strip_count;
mod shell_switcher;
mod shell_tab_fade;
mod shell_window_share;
mod shell_workspace_settings;
mod state_writes;
mod typst_editor;
mod window_find;
mod window_find_shot;
mod word_processor;
