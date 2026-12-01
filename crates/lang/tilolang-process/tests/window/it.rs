//! Hosted-window integration tests (split across `window`, `window_hosted`, and `window_views`
//! so Cargo compiles and links them in parallel while keeping `window`'s pinned tests in place).
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

/// What the process holds allocated is metered, so a test bounds what an operation keeps by the
/// bytes it holds, not by pages the allocator has yet to hand back.
#[global_allocator]
static ALLOCATOR: tilo_test_env::allocation::Meter = tilo_test_env::allocation::Meter;

#[allow(dead_code, reason = "shared window test helper across split binaries")]
mod change_marks;
#[allow(dead_code, reason = "shared window test helper across split binaries")]
mod history_window;
#[allow(dead_code, reason = "shared window test helper across split binaries")]
mod settle;
#[allow(dead_code, reason = "shared window test helper across split binaries")]
mod support;

#[path = "interaction.rs"]
mod interaction;
#[path = "motion.rs"]
mod motion;

#[path = "hosted.rs"]
mod hosted;
