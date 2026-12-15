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

#[allow(
    dead_code,
    reason = "each test reads what it needs of the change marks"
)]
mod change_marks;
#[allow(dead_code, reason = "shared window test helper across split binaries")]
mod history_window;

#[path = "board.rs"]
mod board;
#[path = "dev_id.rs"]
mod dev_id;
#[path = "forms.rs"]
mod forms;
#[path = "gallery_close.rs"]
mod gallery_close;
#[path = "gallery_frames.rs"]
mod gallery_frames;
#[path = "gallery_html.rs"]
mod gallery_html;
#[path = "gallery_pages.rs"]
mod gallery_pages;
#[path = "gallery_sidebar.rs"]
mod gallery_sidebar;
#[path = "gallery_start.rs"]
mod gallery_start;
#[path = "keymodes.rs"]
mod keymodes;
#[path = "mentions.rs"]
mod mentions;
#[path = "narrow.rs"]
mod narrow;
#[path = "open_by.rs"]
mod open_by;
#[path = "rust_app.rs"]
mod rust_app;
#[allow(dead_code, reason = "shared window test helper")]
mod settle;
mod support;
#[path = "text_keys.rs"]
mod text_keys;
#[path = "video_decode.rs"]
mod video_decode;
#[path = "views.rs"]
mod views;
