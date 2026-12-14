//! The platform integration without a window: the resources of tilolang apps in the device's
//! store, the published surface, and replicas of one workspace running the real compiled
//! packages.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    dead_code,
    unused_imports,
    clippy::needless_pass_by_value,
    reason = "test assertions"
)]

mod block_search;
mod bytes;
mod capture;
mod chained;
mod chat_ban;
mod chat_copylink;
mod chat_export;
mod chat_recording;
mod chat_window;
mod clocks;
mod code_editor;
mod common;
mod contacts;
mod db_client;
mod device_pages;
mod device_view;
mod diffmerge;
mod disk_usage;
mod disks;
mod document_search;
mod ebook;
mod files;
mod fixtures;
mod handler_steps;
mod held_records;
mod history_words;
mod layout;
mod link_editor;
mod monitor;
mod music;
mod nested_collections;
mod notes_export;
mod notes_window;
mod readers;
mod removed;
mod roots_wait;
mod save_status;
mod settings_windows;
mod shortcuts_draft;
mod slides;
mod spaces;
mod staging;
mod store;
mod todo;
mod totp_search;
mod tube;
mod vault_package;
mod video;
mod window_patches;
mod window_reads;
mod word_changes;
