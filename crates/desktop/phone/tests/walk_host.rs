//! The Android walk's host, run by hand: a person's server and a laptop for a phone in an
//! emulator to sign in to. `tools/android-walk/host.rs` is the host itself, and
//! `tools/android-walk/README.md` runs the walk.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

#[path = "../../../../tools/android-walk/host.rs"]
mod host;
#[path = "server/mod.rs"]
mod server;
#[path = "support/mod.rs"]
mod support;
