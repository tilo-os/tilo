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

#[path = "admission.rs"]
mod admission;
#[path = "agent_control.rs"]
mod agent_control;
#[path = "agent_settings.rs"]
mod agent_settings;
#[path = "chat_2x2.rs"]
mod chat_2x2;
#[path = "closed_tasks.rs"]
mod closed_tasks;
#[path = "controllers.rs"]
mod controllers;
#[path = "desktop_services.rs"]
mod desktop_services;
#[path = "dev_session_apps.rs"]
mod dev_session_apps;
#[path = "devices.rs"]
mod devices;
#[path = "directory.rs"]
mod directory;
#[path = "display_settings.rs"]
mod display_settings;
#[path = "do_action.rs"]
mod do_action;
#[path = "german_surfaces.rs"]
mod german_surfaces;
#[path = "held_record_reads.rs"]
mod held_record_reads;
#[path = "hosted_browser.rs"]
mod hosted_browser;
#[path = "idle_notes.rs"]
mod idle_notes;
#[path = "invitations.rs"]
mod invitations;
#[path = "invite.rs"]
mod invite;
#[path = "launch_ordered.rs"]
mod launch_ordered;
#[path = "layout_placing.rs"]
mod layout_placing;
#[path = "layout_view.rs"]
mod layout_view;
#[path = "live_relay_bound.rs"]
mod live_relay_bound;
#[path = "log_says_once.rs"]
mod log_says_once;
#[path = "native_part.rs"]
mod native_part;
#[path = "no_locale_leaks.rs"]
mod no_locale_leaks;
#[path = "notifications.rs"]
mod notifications;
#[path = "offline_start.rs"]
mod offline_start;
#[path = "overlays_styles.rs"]
mod overlays_styles;
#[path = "panel_services.rs"]
mod panel_services;
#[path = "people_cards.rs"]
mod people_cards;
#[path = "person_workspace.rs"]
mod person_workspace;
#[path = "power.rs"]
mod power;
#[path = "quick_devices.rs"]
mod quick_devices;
#[path = "refounded_workspace.rs"]
mod refounded_workspace;
#[path = "refused_writes.rs"]
mod refused_writes;
#[path = "reopened_tl_window.rs"]
mod reopened_tl_window;
#[path = "repl_api.rs"]
mod repl_api;
#[path = "search.rs"]
mod search;
#[path = "second_device.rs"]
mod second_device;
#[path = "seeded_workspace.rs"]
mod seeded_workspace;
#[path = "shared_desktop.rs"]
mod shared_desktop;
#[path = "sheets_placement.rs"]
mod sheets_placement;
#[path = "shell_navigation.rs"]
mod shell_navigation;
mod shell_people;
#[path = "shell_platform.rs"]
mod shell_platform;
#[path = "shell_record_read.rs"]
mod shell_record_read;
#[path = "shell_theme_live_device.rs"]
mod shell_theme_live_device;
#[path = "speaker_groups.rs"]
mod speaker_groups;
#[path = "startup_timeline.rs"]
mod startup_timeline;
#[path = "styles.rs"]
mod styles;
#[path = "window_share_live.rs"]
mod window_share_live;
