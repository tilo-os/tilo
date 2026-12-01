// Parallel integration test harness (second half of tests/it.rs).
#![allow(
    clippy::arithmetic_side_effects,
    clippy::cast_possible_truncation,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    clippy::unwrap_used,
    reason = "in a test these are the assertion, not a hazard"
)]

#[allow(
    dead_code,
    reason = "shared by parallel test binaries; each binary uses a subset of harness helpers"
)]
#[path = "headless/harness.rs"]
mod harness;

#[path = "hotplug.rs"]
mod hotplug;
#[path = "layers.rs"]
mod layers;
#[path = "output_management.rs"]
mod output_management;
#[path = "presenter.rs"]
mod presenter;
#[path = "server_side_decorations.rs"]
mod server_side_decorations;
#[path = "shared_window_color.rs"]
mod shared_window_color;
#[path = "surface_frames.rs"]
mod surface_frames;
#[path = "xwayland.rs"]
mod xwayland;
#[path = "xwayland_dnd.rs"]
mod xwayland_dnd;
