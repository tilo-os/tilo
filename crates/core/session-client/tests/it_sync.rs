// Parallel integration test harness (second half of tests/it.rs).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    clippy::unwrap_used,
    reason = "in a test these are the assertion, not a hazard"
)]

tilo_automerge_isolate::test_worker!();

#[path = "support/mod.rs"]
mod support;

#[path = "support/native.rs"]
mod native;

#[path = "on_demand_records.rs"]
mod on_demand_records;
#[path = "one_write_path.rs"]
mod one_write_path;
#[path = "outbox_replay.rs"]
mod outbox_replay;
#[path = "own_workspace.rs"]
mod own_workspace;
#[path = "place_workspace.rs"]
mod place_workspace;
#[path = "plain_http.rs"]
mod plain_http;
#[path = "reader_set_reads.rs"]
mod reader_set_reads;
#[path = "recovery.rs"]
mod recovery;
#[path = "resume.rs"]
mod resume;
#[path = "revoked_device_history.rs"]
mod revoked_device_history;
#[path = "routed_actions.rs"]
mod routed_actions;
#[path = "server_restart.rs"]
mod server_restart;
#[path = "session_store.rs"]
mod session_store;
#[path = "surface_by_hash.rs"]
mod surface_by_hash;
#[path = "write_before_record.rs"]
mod write_before_record;
