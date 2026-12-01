#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    dead_code,
    unused_imports,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]
// Parallel integration test harness (second half of tests/it.rs).

#[path = "support/mod.rs"]
mod support;

#[path = "page.rs"]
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
