// One test binary instead of one per file; #[path] keeps the files in place.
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

#[path = "buffer_formats.rs"]
mod buffer_formats;
#[path = "capture.rs"]
mod capture;
#[path = "clipboard.rs"]
mod clipboard;
#[path = "color_management_protocol.rs"]
mod color_management_protocol;
#[path = "dnd.rs"]
mod dnd;
#[path = "egl_client_api.rs"]
mod egl_client_api;
#[path = "gamma.rs"]
mod gamma;
#[path = "hdr_surface_colour.rs"]
mod hdr_surface_colour;
#[path = "headless.rs"]
mod headless;
