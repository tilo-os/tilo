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

#[allow(
    dead_code,
    reason = "shared test harness across split integration test binaries"
)]
#[path = "common/mod.rs"]
mod common;

#[path = "agent_environments.rs"]
mod agent_environments;
#[path = "agent_story.rs"]
mod agent_story;
#[path = "app_records.rs"]
mod app_records;
#[path = "canvas_ask.rs"]
mod canvas_ask;
#[path = "canvas_turn_open.rs"]
mod canvas_turn_open;
#[path = "continuity_chip.rs"]
mod continuity_chip;
#[path = "delete_workspace.rs"]
mod delete_workspace;
#[path = "device_record.rs"]
mod device_record;
#[path = "file_clipboard.rs"]
mod file_clipboard;
#[path = "first_app.rs"]
mod first_app;
#[path = "fresh_desktop.rs"]
mod fresh_desktop;
#[path = "inline_edit.rs"]
mod inline_edit;
#[path = "kept_apps.rs"]
mod kept_apps;
#[path = "launch.rs"]
mod launch;
#[path = "launch_question_focus.rs"]
mod launch_question_focus;
#[path = "layout.rs"]
mod layout;
#[path = "lock_follows.rs"]
mod lock_follows;
#[path = "logging.rs"]
mod logging;
#[path = "no_workspace_copy.rs"]
mod no_workspace_copy;
#[path = "own_api.rs"]
mod own_api;
#[path = "palette_captures.rs"]
mod palette_captures;
#[path = "people.rs"]
mod people;
#[path = "people_bar.rs"]
mod people_bar;
#[path = "people_kept.rs"]
mod people_kept;
#[path = "presenting.rs"]
mod presenting;
#[path = "region_formats.rs"]
mod region_formats;
#[path = "send_box_targets.rs"]
mod send_box_targets;
#[path = "services.rs"]
mod services;
#[path = "settings_roam.rs"]
mod settings_roam;
#[path = "setup_walk.rs"]
mod setup_walk;
#[path = "sheet_frames.rs"]
mod sheet_frames;
#[path = "shortcut_effects.rs"]
mod shortcut_effects;
#[path = "shortcut_guide.rs"]
mod shortcut_guide;
#[path = "strips_tabs.rs"]
mod strips_tabs;
#[path = "tasks_done.rs"]
mod tasks_done;
#[path = "test_control.rs"]
mod test_control;
#[path = "theme_package.rs"]
mod theme_package;
#[path = "tools.rs"]
mod tools;
#[path = "tray.rs"]
mod tray;
#[path = "visual_alerts.rs"]
mod visual_alerts;
#[path = "window_bar_actions.rs"]
mod window_bar_actions;
#[path = "window_menu_probe.rs"]
mod window_menu_probe;
#[path = "windows_compat.rs"]
mod windows_compat;
#[path = "workspaces.rs"]
mod workspaces;
