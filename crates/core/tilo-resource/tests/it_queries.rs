#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]
// Parallel integration test harness (second half of tests/it.rs).

#[path = "by_app.rs"]
pub mod by_app;
#[path = "data_enum.rs"]
pub mod data_enum;
#[path = "dates.rs"]
pub mod dates;
#[path = "edit_arguments.rs"]
pub mod edit_arguments;
#[path = "footprint.rs"]
pub mod footprint;
#[path = "housekeeping_tag.rs"]
pub mod housekeeping_tag;
#[path = "incoming_message.rs"]
pub mod incoming_message;
#[path = "incremental.rs"]
pub mod incremental;
#[path = "keyed.rs"]
pub mod keyed;
#[path = "malformed_items.rs"]
pub mod malformed_items;
#[path = "one_pass_reads.rs"]
pub mod one_pass_reads;
#[path = "outbox.rs"]
pub mod outbox;
#[path = "page.rs"]
pub mod page;
#[path = "paths.rs"]
pub mod paths;
#[path = "schema.rs"]
pub mod schema;
#[path = "shape.rs"]
pub mod shape;
#[path = "upsert.rs"]
pub mod upsert;
