#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

mod abi_additions;
mod actor;
mod agent;
mod blocks;
mod bytes;
mod calendar_origins;
mod calls_by_address;
mod capture;
mod common;
mod components;
mod coverage;
mod effects;
mod errors;
mod groups;
mod ids_lock;
mod json;
mod keys;
mod language;
mod layout;
mod live;
mod multifile;
mod native;
mod origins;
mod outcomes;
mod placement;
mod provenance;
mod ranges;
mod roundtrip;
mod screen;
mod search;
mod semantics;
mod shadowing;
mod std_entropy;
mod template_scope;
mod text_math;
mod titles;
mod triggers;
mod typed_actions;
mod unions;
mod wasm;
mod width;
mod written;
