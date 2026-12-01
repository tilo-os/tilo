#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]
// One test binary instead of one per file; #[path] keeps the files in place.

#[path = "support/mod.rs"]
mod support;

#[path = "abi_parity.rs"]
mod abi_parity;
#[path = "authority.rs"]
mod authority;
#[path = "boundaries.rs"]
mod boundaries;
#[path = "bytes.rs"]
mod bytes;
#[path = "calendar.rs"]
mod calendar;
#[path = "call_by_address.rs"]
mod call_by_address;
#[path = "carried_rust.rs"]
mod carried_rust;
#[path = "clipboard.rs"]
mod clipboard;
#[path = "counter.rs"]
mod counter;
#[path = "digest.rs"]
mod digest;
#[path = "engine.rs"]
mod engine;
#[path = "guard_clock.rs"]
mod guard_clock;
#[path = "offered_while_undecided.rs"]
mod offered_while_undecided;

#[path = "effects.rs"]
mod effects;
#[path = "event_values.rs"]
mod event_values;
#[path = "filters.rs"]
mod filters;
#[path = "foreign_readings.rs"]
mod foreign_readings;
#[path = "held_records.rs"]
mod held_records;
#[path = "history_review.rs"]
mod history_review;
#[path = "image.rs"]
mod image;
#[path = "interpolation.rs"]
mod interpolation;
#[path = "invoker_app.rs"]
mod invoker_app;
#[path = "json.rs"]
mod json;
#[path = "list.rs"]
mod list;
#[path = "members.rs"]
mod members;
#[path = "multi_select.rs"]
mod multi_select;
#[path = "names.rs"]
mod names;
mod nested_proposals;
#[path = "outcomes.rs"]
mod outcomes;
#[path = "outside.rs"]
mod outside;
