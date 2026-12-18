// One test binary instead of one per file: each tests/*.rs linked this whole
// crate separately, and its test binaries were the tree's largest link. #[path]
// keeps the files where they are; nextest runs each test in its own process, so
// tests that touch process state keep the isolation separate binaries gave them.
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::expect_used,
    clippy::float_cmp,
    clippy::indexing_slicing,
    clippy::needless_pass_by_value,
    clippy::panic,
    clippy::significant_drop_tightening,
    clippy::string_slice,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::unreachable,
    clippy::unused_self,
    clippy::unwrap_used,
    clippy::used_underscore_binding,
    reason = "in a test these are the assertion, not a hazard"
)]

// A site admits its members' records through an Automerge worker: this binary
// is that worker, as the session's own is.
tilo_automerge_isolate::test_worker!();

#[path = "common/mod.rs"]
mod common;

mod a11y_field_value;
#[path = "api_send.rs"]
mod api_send;
#[path = "ask.rs"]
mod ask;
#[path = "bar_panels.rs"]
mod bar_panels;
#[path = "canvas_chrome.rs"]
mod canvas_chrome;
#[path = "canvas_point.rs"]
mod canvas_point;
#[path = "clipboard_devices.rs"]
mod clipboard_devices;
#[path = "clipboard_files.rs"]
mod clipboard_files;
#[path = "collab.rs"]
mod collab;
#[path = "confirm.rs"]
mod confirm;
#[path = "daemon_relink.rs"]
mod daemon_relink;
#[path = "daemon_start.rs"]
mod daemon_start;
#[path = "file_question.rs"]
mod file_question;
#[path = "files_place.rs"]
mod files_place;
#[path = "find_records.rs"]
mod find_records;
#[path = "float_windows.rs"]
mod float_windows;
#[path = "hosted_windows.rs"]
mod hosted_windows;
#[path = "idle_pass.rs"]
mod idle_pass;
#[path = "input_method.rs"]
mod input_method;
#[path = "join.rs"]
mod join;
#[path = "launch_decided_ahead.rs"]
mod launch_decided_ahead;
#[path = "launcher_launch.rs"]
mod launcher_launch;
#[path = "layout_record.rs"]
mod layout_record;
#[path = "live_activities.rs"]
mod live_activities;
#[path = "lockdown_live.rs"]
mod lockdown_live;
#[path = "machine_plan.rs"]
mod machine_plan;
#[path = "owner_control.rs"]
mod owner_control;
#[path = "part_view.rs"]
mod part_view;
#[path = "placed_apps.rs"]
mod placed_apps;
#[path = "poker_between_devices.rs"]
mod poker_between_devices;
#[path = "portal_link.rs"]
mod portal_link;
#[path = "primary_display.rs"]
mod primary_display;
#[path = "recents.rs"]
mod recents;
#[path = "scratchpad_between_devices.rs"]
mod scratchpad_between_devices;
#[path = "shared_checklist_between_devices.rs"]
mod shared_checklist_between_devices;
#[path = "shared_input.rs"]
mod shared_input;
#[path = "sheets.rs"]
mod sheets;
#[path = "shell_a11y.rs"]
mod shell_a11y;
#[path = "shell_displays.rs"]
mod shell_displays;
#[path = "shell_screen.rs"]
mod shell_screen;
#[path = "shell_secret.rs"]
mod shell_secret;
#[path = "shell_themes.rs"]
mod shell_themes;
#[path = "theme_package_process.rs"]
mod theme_package_process;
#[path = "traditional_desktop.rs"]
mod traditional_desktop;
#[path = "type_in_a_tl_app.rs"]
mod type_in_a_tl_app;
#[path = "vpn.rs"]
mod vpn;
#[path = "window_chrome.rs"]
mod window_chrome;
#[path = "window_history_reach.rs"]
mod window_history_reach;
#[path = "window_menu.rs"]
mod window_menu;
#[path = "youtube_client.rs"]
mod youtube_client;
