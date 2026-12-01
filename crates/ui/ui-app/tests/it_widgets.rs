// One test binary instead of one per file: each `tests/*.rs` linked the whole
// crate separately (52 binaries, 14.1 GB, 112 s). Files stay where they are;
// #[path] pulls them in as modules. nextest still runs each test in its own
// process, so tests that touch process state stay isolated.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::panic,
    clippy::unreachable,
    clippy::float_cmp,
    clippy::arithmetic_side_effects,
    clippy::items_after_statements,
    clippy::used_underscore_binding,
    clippy::redundant_closure,
    clippy::too_many_lines,
    clippy::unnecessary_literal_bound,
    reason = "in a test these are the assertion, not a hazard"
)]
#![allow(
    clippy::disallowed_methods,
    reason = "integration tests may time and wait on the real clock; the rule guards the library"
)]
#![allow(
    unused_imports,
    clippy::wildcard_imports,
    reason = "a moved widget test opens the toolkit's names with one prelude and uses a subset"
)]
#![allow(
    clippy::doc_markdown,
    clippy::map_unwrap_or,
    clippy::ref_as_ptr,
    clippy::similar_names,
    clippy::unnecessary_wraps,
    reason = "a widget test builds its probe fixtures and scenes by hand; the shapes are the assertion, not a library a caller keeps"
)]
#![allow(
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::collapsible_if,
    clippy::default_trait_access,
    clippy::empty_line_after_doc_comments,
    clippy::format_collect,
    clippy::format_push_string,
    clippy::large_enum_variant,
    clippy::large_stack_arrays,
    clippy::manual_assert_eq,
    clippy::manual_find,
    clippy::manual_midpoint,
    clippy::many_single_char_names,
    clippy::match_wildcard_for_single_variants,
    clippy::missing_errors_doc,
    clippy::needless_collect,
    clippy::needless_pass_by_value,
    clippy::needless_range_loop,
    clippy::needless_raw_string_hashes,
    clippy::or_fun_call,
    clippy::panic_in_result_fn,
    clippy::redundant_clone,
    clippy::redundant_closure_for_method_calls,
    clippy::result_large_err,
    clippy::semicolon_if_nothing_returned,
    clippy::significant_drop_in_scrutinee,
    clippy::significant_drop_tightening,
    clippy::struct_excessive_bools,
    clippy::type_complexity,
    clippy::unchecked_time_subtraction,
    clippy::unicode_not_nfc,
    clippy::uninlined_format_args,
    clippy::unreadable_literal,
    clippy::unused_self,
    clippy::useless_conversion,
    reason = "the toolkit's unit tests moved here, and the crate they came from allows these"
)]

#[allow(
    dead_code,
    reason = "shared test harness across split integration test binaries"
)]
#[path = "support/mod.rs"]
mod support;

#[path = "accessibility_geometry.rs"]
mod accessibility_geometry;
#[path = "bound_component_dispatch.rs"]
mod bound_component_dispatch;
#[path = "colorpicker_hex_input.rs"]
mod colorpicker_hex_input;
#[path = "component_controls.rs"]
mod component_controls;
#[path = "component_coverage.rs"]
mod component_coverage;
#[path = "component_feedback.rs"]
mod component_feedback;
#[path = "component_part_fill.rs"]
mod component_part_fill;
#[path = "component_tests.rs"]
mod component_tests;
#[path = "control_hints_component.rs"]
mod control_hints_component;
#[path = "data_table_test.rs"]
mod data_table_test;
#[path = "data_widget_text_alignment.rs"]
mod data_widget_text_alignment;
#[path = "filled_control_labels_are_readable.rs"]
mod filled_control_labels_are_readable;
#[path = "filling_child_keeps_its_share.rs"]
mod filling_child_keeps_its_share;
#[path = "finish_render.rs"]
mod finish_render;
#[path = "fractional_scale_render.rs"]
mod fractional_scale_render;
#[path = "headless_app_test.rs"]
mod headless_app_test;
#[path = "history_mode_focus.rs"]
mod history_mode_focus;
#[cfg(target_os = "linux")]
#[path = "host_chrome_header_bar.rs"]
mod host_chrome_header_bar;
#[cfg(target_os = "macos")]
#[path = "host_chrome_macos.rs"]
mod host_chrome_macos;
#[path = "host_chrome_menus.rs"]
mod host_chrome_menus;
#[path = "host_chrome_windows_items.rs"]
mod host_chrome_windows_items;
#[path = "incremental_render_regressions.rs"]
mod incremental_render_regressions;
#[path = "live_pictures.rs"]
mod live_pictures;
#[path = "menu_highlight_render.rs"]
mod menu_highlight_render;
#[path = "menu_material_contrast.rs"]
mod menu_material_contrast;
#[path = "native_scenario.rs"]
mod native_scenario;
#[path = "overlay_test.rs"]
mod overlay_test;
mod package_primary;
#[path = "painter_aot.rs"]
mod painter_aot;
#[path = "pointer_replay.rs"]
mod pointer_replay;
#[path = "pointer_replay_carry.rs"]
mod pointer_replay_carry;
#[path = "presence_context.rs"]
mod presence_context;
#[path = "presence_draft.rs"]
mod presence_draft;
#[path = "presence_experience_test.rs"]
mod presence_experience_test;
#[path = "scrollable_test.rs"]
mod scrollable_test;
#[path = "slide_box.rs"]
mod slide_box;
#[path = "tooltip_render_test.rs"]
mod tooltip_render_test;
#[path = "undo_the_agents_work.rs"]
mod undo_the_agents_work;
#[path = "wake_scope_host.rs"]
mod wake_scope_host;
