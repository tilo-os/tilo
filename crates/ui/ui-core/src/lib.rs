#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::collapsible_if,
    clippy::default_trait_access,
    clippy::doc_markdown,
    clippy::empty_line_after_doc_comments,
    clippy::format_collect,
    clippy::format_push_string,
    clippy::implicit_hasher,
    clippy::indexing_slicing,
    clippy::items_after_statements,
    clippy::items_after_test_module,
    clippy::large_enum_variant,
    clippy::large_stack_arrays,
    clippy::manual_assert_eq,
    clippy::manual_find,
    clippy::manual_midpoint,
    clippy::many_single_char_names,
    clippy::map_unwrap_or,
    clippy::match_wildcard_for_single_variants,
    clippy::missing_errors_doc,
    clippy::needless_collect,
    clippy::needless_pass_by_value,
    clippy::needless_range_loop,
    clippy::needless_raw_string_hashes,
    clippy::or_fun_call,
    clippy::panic_in_result_fn,
    clippy::redundant_clone,
    clippy::redundant_closure,
    clippy::redundant_closure_for_method_calls,
    clippy::ref_as_ptr,
    clippy::result_large_err,
    clippy::semicolon_if_nothing_returned,
    clippy::significant_drop_in_scrutinee,
    clippy::significant_drop_tightening,
    clippy::similar_names,
    clippy::struct_excessive_bools,
    clippy::too_many_lines,
    clippy::type_complexity,
    clippy::unchecked_time_subtraction,
    clippy::unicode_not_nfc,
    clippy::uninlined_format_args,
    clippy::unnecessary_literal_bound,
    clippy::unnecessary_wraps,
    clippy::unreadable_literal,
    clippy::unused_self,
    clippy::used_underscore_binding,
    clippy::useless_conversion,
    reason = "migration stack lint debt is scoped to this target"
)]
#![cfg_attr(
    target_arch = "wasm32",
    allow(
        dead_code,
        reason = "the browser build compiles native-host plumbing it never drives: the App runner, broker transport and offscreen renderer are its only callers"
    )
)]
#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "unit tests may drive real threads and wait on the real clock; the rule guards the library"
    )
)]

//! The Tilo UI toolkit: retained-mode, CRDT-native widgets.
//!
//! # One version of each crate in the stack
//!
//! A widget tree hands scenes to `vello`, sizes nodes in the same `taffy` tree, receives
//! `winit` events, and mutates the same `automerge` document. The workspace pins every member
//! to one version of each, so a crate declares the dependency it uses: `vello::Scene`, a
//! `winit::event::WindowEvent`, `automerge::AutoCommit`. The toolkit re-exports `accesskit`,
//! `automerge` and `taffy` because its own API names their types.

#![cfg_attr(
    test,
    allow(
        clippy::disallowed_methods,
        reason = "unit tests may drive real threads and wait on the real clock; the rule guards the library"
    )
)]
#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::unreachable,
        clippy::float_cmp,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

pub mod author;
pub mod control_hints;
pub mod control_notice;
/// What is running: one cancellable job with a body, which the whole system can see and which outlives
/// the window that started it.
pub mod jobs;
/// The person's presence said and heard on the connection an app's launcher handed it, which
/// the runner installs before the app starts.
#[cfg(not(target_arch = "wasm32"))]
pub mod presence_line;
pub mod settings_device;
pub mod shot_frame;
pub mod surface_services;
/// The actions the host publishes itself, named for apps to call through `ui`.
pub use {tilo_app_id::apps, tilo_app_id::chat};
pub mod shell;
extern crate self as tilo_ui;
/// The app surface an app's changes are decided against, kept with the collab client that names it on
/// every signed op.
#[cfg(feature = "model")]
pub use collab_types::app_surface;
pub mod auth_backdrop;
#[cfg(feature = "model")]
pub mod call_pictures;
#[cfg(feature = "model")]
pub use tilo_actions::shown as shown_actions;

#[cfg(feature = "model")]
pub use tilo_actions::remote::native_media;
pub use {tilo_ui_paint::color, tilo_ui_paint::color_compat};
#[cfg(feature = "model")]
pub mod activity_wire;
pub mod component_catalogue;
pub mod composition;
pub mod content;
pub mod element_pictures;
pub mod files;
pub mod floating_layer;
pub mod history_api;
#[cfg(not(all(windows, feature = "native")))]
#[path = "host_notifications_unsupported.rs"]
pub mod host_notifications;
#[cfg(all(windows, feature = "native"))]
pub use tilo_process_services::notify::windows_toasts as host_notifications;
#[cfg(all(test, feature = "model", feature = "broker-transport"))]
mod external_moderation_tests;
pub mod hosted_window;
/// What a frame shows an inspector, a screen reader and an automated check: the widget and
/// semantic tree, the named targets a caller addresses, and the accessibility issues it reports.
pub mod inspection;
pub mod lift;
pub mod live_activity;
pub mod live_pictures;
#[cfg(feature = "model")]
pub mod operation_target;
#[cfg(all(feature = "local-daemons", feature = "model"))]
pub mod own_photo;
pub mod passcode_keyboard;
pub mod pictures;
pub mod served_content;
/// Where each settings section is kept, and so published: `settings/<section>` for the person's,
/// `devices/<device>/settings/<section>` for the device's.
#[cfg(feature = "model")]
pub use settings_store::placement as settings_placement;
/// The verb a setting is set by, `set-<field>`: each field of a settings section has its own.
#[cfg(feature = "model")]
pub use settings_store::workspace::verb as setting_verb;
pub use tilo_ui_paint::raster;
/// The shell's keyboard shortcut table (actions, their chords and the defaults) as the settings
/// document keeps it: what every shell host resolves a key press through, the native shell and a
/// browser page alike.
#[cfg(feature = "model")]
pub mod shortcut_table {
    pub use settings_store::hardware::{KeyChord, ShortcutAction, ShortcutConfig};
    pub use settings_store::keyboard_shortcuts::{
        FixedAction, ShortcutHome, fixed_action, fixed_shortcut,
    };
}
/// The widgets and the screen edges things kept at the screen's edges wait at, as the settings
/// document keeps them: what every shell host places them by, the native shell and a browser page
/// alike.
#[cfg(feature = "model")]
pub mod widgets {
    pub use settings_store::widgets::{
        DockEdge, Place, ShowMode, WidgetId, WidgetPrefs, WidgetsPrefs, prefs_key,
    };
}
pub use tilo_lock::deferred;
pub mod reader_hud;
/// Rich text as a component shows it: paragraphs with their marks, and how each reference in them reads
/// (`ui.BlockEditor`'s value), the one model the runtime sends and the window draws.
pub use tilo_ui_graph::rich;
pub mod shell_tabs;
pub mod window_link;
pub mod window_name;
pub mod window_share;
pub mod window_targets;
pub mod window_toolbar;
/// Private completion receipts shared by native and browser text editors.
pub mod text_input {
    pub use tilo_presentation::text_input::{Failure, Receipt, Resolver};
}
pub mod terminal;
pub mod widget;
pub mod window_icon;

/// The AccessKit types the bridge and the headless driver hand back, re-exported so an app crate
/// can name them (`tilo_ui::accesskit::Role`) without taking its own dependency on a version that must
/// match this one exactly.
pub use accesskit;
pub use automerge;
pub use color_compat::ColorCompat;
pub use taffy;
pub use tilo_actions;
/// The one image codec: sniff, decode, encode and transform pixels, with the browser's own codecs on
/// the web.
pub use tilo_image_codec as image_codec;
/// Locks that hand out a poisoned lock's guard (`ui::lock::MutexRecover`).
pub use tilo_lock as lock;
/// The async runtime model: the app runtime off the UI thread, the CPU pool, the file-I/O pool and
/// `block_on` for synchronous entry points.
pub use tilo_rt as rt;
pub use {pictures::BLOB_SCHEME, pictures::Pictures, pictures::Shown as ShownPicture};
pub use {pictures::lend_content, pictures::set_remote_fetcher};
pub use {
    reader_hud::HudAction, reader_hud::HudControls, reader_hud::HudPlacement, reader_hud::HudSide,
    reader_hud::HudSwatch, reader_hud::MarkerDrag, reader_hud::SelectionHud,
};
pub use {
    tilo_text_layout::paragraph::ComposedLine, tilo_text_layout::paragraph::ParagraphBox,
    tilo_text_layout::paragraph::ParagraphOptions, tilo_text_layout::paragraph::compose_paragraph,
};

/// The word-boundary corrections every text field applies, for an input method that commits whole words
/// itself (the on-screen keyboard).
pub mod autocorrect {
    pub use spellcheck::contraction;
}
/// Whether this build carries the native runner's services (the `native` feature). A widget
/// above the toolkit that starts a native service, as a declared video starts its media engine,
/// asks this: the toolkit's features are the toolkit's own.
pub const NATIVE: bool = cfg!(feature = "native");
pub use widget::ModelView;
pub use {
    widget::Card, widget::CardGrid, widget::Section, widget::card_column_width,
    widget::card_columns,
};
pub use {widget::EditOutcome, widget::EditableLabel};
pub use {widget::NavItem, widget::NavList, widget::NavSection};

// Re-exported so an app reaches the whole history stack through `tilo_ui::`
// without knowing the module layout.
#[cfg(feature = "model")]
pub use collab_types::presence::CallPresence;
pub use {
    tilo_presence::Availability, tilo_presence::IDLE_AFTER, tilo_presence::INFERRED_STATUS_TTL,
    tilo_presence::LiveStatus, tilo_presence::MAX_STATUS_CHARS, tilo_presence::PresenceVisibility,
    tilo_presence::StatusOrigin, tilo_presence::StatusSharing,
};

#[cfg(feature = "native")]
pub mod physical_input_trace;
#[cfg(all(feature = "native", feature = "test-support"))]
#[doc(hidden)]
pub use physical_input_trace::Trace as NativePhysicalInputTrace;
pub mod semantic_outline;

pub mod retained_widgets;

/// Components as a test builds them: a node with its props, parts and views, without a document.
#[cfg(any(test, feature = "test-support"))]
pub mod component_testing;

/// The settings model and store an app's settings tests declare their schema and write through.
#[cfg(feature = "test-support")]
#[doc(hidden)]
pub use settings_model;
#[cfg(all(feature = "model", feature = "test-support"))]
#[doc(hidden)]
pub use settings_store;

// Tests of the base that drive the widgets above it.
#[cfg(test)]
#[path = "accesskit_bridge/tests.rs"]
mod accesskit_bridge_tests;
#[cfg(test)]
#[path = "component/coverage_tests.rs"]
mod component_coverage_tests;
#[cfg(test)]
#[path = "i18n/tests.rs"]
mod i18n_tests;
#[cfg(test)]
#[path = "ime/tests.rs"]
mod ime_tests;
#[cfg(test)]
#[path = "keycaps/tests.rs"]
mod keycaps_tests;
#[cfg(test)]
#[path = "part_paint/tests.rs"]
mod part_paint_tests;
#[cfg(test)]
#[cfg(not(feature = "lazy-painter"))]
#[path = "part_paint/wasm_tests.rs"]
mod part_paint_wasm_tests;
#[cfg(test)]
#[path = "presence/draft/tests.rs"]
mod presence_draft_tests;
#[cfg(test)]
#[cfg(feature = "model")]
#[path = "presence/key/view_key_tests.rs"]
mod presence_key_view_key_tests;
/// A session must not paint its own member, and must go on
/// painting everybody else. Both halves are asserted here: the second
/// is the one that keeps a fix in this area from hiding the workspace.
#[cfg(test)]
#[cfg(feature = "model")]
#[path = "presence/own_identity_tests.rs"]
mod presence_own_identity_tests;
#[cfg(test)]
#[path = "richtext/retained_layout_tests.rs"]
mod richtext_retained_layout_tests;
#[cfg(test)]
#[path = "scene_parts/widget_keys/tests.rs"]
mod scene_parts_widget_keys_tests;
#[cfg(test)]
#[path = "secret_paint/tests.rs"]
mod secret_paint_tests;
#[cfg(test)]
#[path = "surface/tests.rs"]
mod surface_tests;
#[cfg(test)]
#[path = "theme_bundle/tests.rs"]
mod theme_bundle_tests;
#[cfg(test)]
#[path = "widget/binding/tests.rs"]
mod widget_binding_tests;
#[cfg(test)]
#[path = "widget/keyboard_entry_tests.rs"]
mod widget_keyboard_entry_tests;
#[cfg(test)]
#[path = "widget/scrollable_placement_tests.rs"]
mod widget_layout_scrollable_placement_tests;
#[cfg(test)]
#[path = "widget/layout/tests.rs"]
mod widget_layout_tests;
#[cfg(test)]
#[path = "widget/native_view/tests.rs"]
mod widget_native_view_tests;
#[cfg(test)]
#[path = "widget/resource_operation/tests.rs"]
mod widget_resource_operation_tests;
#[cfg(test)]
#[path = "widget/spacer/tests.rs"]
mod widget_spacer_tests;
