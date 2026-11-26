#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::cast_possible_wrap,
    clippy::cast_possible_truncation,
    clippy::cast_precision_loss,
    clippy::many_single_char_names,
    clippy::too_many_lines,
    reason = "a failed unwrap or index in a test is its assertion, sizes are small, and a scenario reads best as one walk"
)]
// One test binary instead of one per file; #[path] keeps the files in place.

#[path = "blobs.rs"]
mod blobs;
#[path = "common/mod.rs"]
mod common;
#[path = "merge.rs"]
mod merge;
#[path = "network.rs"]
mod network;
#[path = "permissions.rs"]
mod permissions;
#[path = "scale.rs"]
mod scale;
#[path = "servers.rs"]
mod servers;
#[path = "sparse.rs"]
mod sparse;
#[path = "speed.rs"]
mod speed;
