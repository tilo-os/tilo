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

#[path = "widgets.rs"]
mod widgets;
