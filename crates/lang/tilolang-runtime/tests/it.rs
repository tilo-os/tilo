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
mod page;
#[path = "pdf.rs"]
mod pdf;
#[path = "programs.rs"]
mod programs;
#[path = "props.rs"]
mod props;
#[path = "provenance.rs"]
mod provenance;
#[path = "published_actions.rs"]
mod published_actions;
#[path = "queries.rs"]
mod queries;
#[path = "random.rs"]
mod random;
#[path = "ranked.rs"]
mod ranked;
#[path = "reaches.rs"]
mod reaches;
#[path = "record_lists.rs"]
mod record_lists;
#[path = "rich_text.rs"]
mod rich_text;
#[path = "runs.rs"]
mod runs;
#[path = "save_outcome.rs"]
mod save_outcome;
#[path = "scoped_views.rs"]
mod scoped_views;
#[path = "seeded_ids.rs"]
mod seeded_ids;
#[path = "shown_state.rs"]
mod shown_state;
#[path = "spot_presence.rs"]
mod spot_presence;
#[path = "styles.rs"]
mod styles;
#[path = "sync.rs"]
mod sync;
#[path = "text.rs"]
mod text;
#[path = "text_math.rs"]
mod text_math;
#[path = "time.rs"]
mod time;
#[path = "time_reads.rs"]
mod time_reads;
#[path = "view_arguments.rs"]
mod view_arguments;
#[path = "view_state_seed.rs"]
mod view_state_seed;
#[path = "wall_clock.rs"]
mod wall_clock;
#[path = "web.rs"]
mod web;
#[path = "window_bar.rs"]
mod window_bar;
#[path = "words.rs"]
mod words;
