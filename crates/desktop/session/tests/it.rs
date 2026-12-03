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

#[path = "a11y_export.rs"]
mod a11y_export;
#[path = "added_device.rs"]
mod added_device;
#[path = "app_documents.rs"]
mod app_documents;
#[path = "app_open_budget.rs"]
mod app_open_budget;
#[path = "app_sheets.rs"]
mod app_sheets;
#[path = "app_socket.rs"]
mod app_socket;
#[path = "ask_banner.rs"]
mod ask_banner;
#[path = "automation.rs"]
mod automation;
#[path = "canvas_persists.rs"]
mod canvas_persists;
#[path = "clipboard_reading.rs"]
mod clipboard_reading;
#[path = "continuity.rs"]
mod continuity;
#[path = "device_branch.rs"]
mod device_branch;
#[path = "displays.rs"]
mod displays;
#[path = "firstboot.rs"]
mod firstboot;
#[path = "flow_four_devices.rs"]
mod flow_four_devices;
#[path = "home_find.rs"]
mod home_find;
#[path = "layout_gestures.rs"]
mod layout_gestures;
#[path = "layout_shortcuts.rs"]
mod layout_shortcuts;
#[path = "layout_verbs.rs"]
mod layout_verbs;
#[path = "library_items.rs"]
mod library_items;
#[path = "machine_isolation.rs"]
mod machine_isolation;
// The session that holds nothing of its own: its workspaces are its device daemon's.
#[path = "no_view_call.rs"]
mod no_view_call;
#[path = "notification_agent.rs"]
mod notification_agent;
#[path = "origin_connector.rs"]
mod origin_connector;
#[path = "overlays.rs"]
mod overlays;
#[path = "people_between_devices.rs"]
mod people_between_devices;
#[path = "person_gains_a_server.rs"]
mod person_gains_a_server;
#[path = "photos_folder_import.rs"]
mod photos_folder_import;
#[path = "render_channel.rs"]
mod render_channel;
#[path = "rotation.rs"]
mod rotation;
#[path = "service_sessions.rs"]
mod service_sessions;
#[path = "session.rs"]
mod session;
#[path = "settings_hints_verb.rs"]
mod settings_hints_verb;
#[path = "shell.rs"]
mod shell;
#[path = "shell_cull.rs"]
mod shell_cull;
#[path = "slides_help_reference.rs"]
mod slides_help_reference;
#[path = "slides_presenting.rs"]
mod slides_presenting;
#[path = "strips_gestures.rs"]
mod strips_gestures;
#[path = "style_packages.rs"]
mod style_packages;
#[path = "surface_input_frames.rs"]
mod surface_input_frames;
#[path = "surface_lifted.rs"]
mod surface_lifted;
#[path = "surface_list_controls.rs"]
mod surface_list_controls;
#[path = "targets_of_the_drawn_page.rs"]
mod targets_of_the_drawn_page;
#[path = "theme_reaches_windows.rs"]
mod theme_reaches_windows;
#[path = "unheld_workspace.rs"]
mod unheld_workspace;
#[path = "well_policy.rs"]
mod well_policy;
#[path = "window_accent.rs"]
mod window_accent;
#[path = "window_layout.rs"]
mod window_layout;
#[path = "window_notes.rs"]
mod window_notes;
mod window_room;
#[path = "windows_across_devices.rs"]
mod windows_across_devices;
#[path = "workspace_agents.rs"]
mod workspace_agents;
