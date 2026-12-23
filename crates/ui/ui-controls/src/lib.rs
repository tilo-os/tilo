//! The Tilo UI toolkit's controls: what every view is built from below the toolkit's larger
//! widgets. Buttons, text and the text field with its completion and spelling, the context menu
//! and its send box, popovers and floating lists, scroll bars and scroll regions, rows, columns and
//! containers, badges, chips, gauges and progress, and the stores, selections and picks they
//! share. The toolkit (`tilo-ui`) builds on them; they know nothing of it.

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
        reason = "the browser build compiles the personal dictionary's native store, which only a native host drives"
    )
)]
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

extern crate self as tilo_ui_controls;

pub mod bind;
pub mod widget;
pub use bind::Bind;
pub mod content_zoom;
pub mod edge_slots;
#[cfg(any(test, feature = "test-support"))]
pub mod frame_probe;
pub mod personal_dictionary;
pub mod pick;
pub mod pointer_replay;
pub mod published;
pub mod shared_selection;
pub mod storage;
#[cfg(any(test, feature = "test-support"))]
pub mod testing;
pub mod text_assistance;

pub mod focus_navigation;
mod web;
pub use web::{button_role_class, write_icon_badge};

include!(concat!(env!("OUT_DIR"), "/component_registry.rs"));

/// The controls' own described components, which a window registers beside the toolkit's.
pub static COMPONENTS: tilo_ui_base::component::Set = tilo_ui_base::component::Set {
    entries: generated_entries,
    parts: GENERATED_PARTS,
    enums: Vec::new,
};
