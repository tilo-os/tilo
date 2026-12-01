#![recursion_limit = "256"]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    clippy::similar_names,
    clippy::single_match_else,
    clippy::string_slice,
    clippy::significant_drop_tightening,
    clippy::many_single_char_names,
    clippy::type_complexity,
    clippy::unused_self,
    clippy::unreachable,
    clippy::future_not_send,
    clippy::arithmetic_side_effects,
    clippy::while_immutable_condition,
    reason = "in a test these are the assertion, not a hazard; one scenario reads in order, and its names are its domain's"
)]
// Parallel integration test harness for `keep` scenarios not pinned to `it`.

tilo_automerge_isolate::test_worker!();

#[allow(
    clippy::large_futures,
    reason = "in a test these are the assertion, not a hazard; a scenario's futures are the size its fixtures make them, and pinning each one only moves that size onto the heap"
)]
mod keep {
    #[path = "common/mod.rs"]
    mod common;

    #[cfg(feature = "agents")]
    #[path = "linux_browser.rs"]
    mod linux_browser;
    #[cfg(feature = "agents")]
    #[path = "linux_turn.rs"]
    mod linux_turn;
    #[path = "machines.rs"]
    mod machines;

    #[cfg(feature = "agents")]
    #[path = "bridged_avatar.rs"]
    mod bridged_avatar;
    #[path = "browser_transport.rs"]
    mod browser_transport;
    #[path = "chat_content.rs"]
    mod chat_content;
    #[path = "drop_frees_address.rs"]
    mod drop_frees_address;
    #[path = "holder_content.rs"]
    mod holder_content;
    #[path = "holder_copies.rs"]
    mod holder_copies;
    #[cfg(feature = "agents")]
    #[path = "hosted_browser.rs"]
    mod hosted_browser;
    #[path = "hosting_member.rs"]
    mod hosting_member;
    #[path = "member_copy.rs"]
    mod member_copy;
    #[cfg(target_os = "linux")]
    #[path = "offloadable_action.rs"]
    mod offloadable_action;
    #[path = "server_daemon.rs"]
    mod server_daemon;
    #[path = "server_member_copy.rs"]
    mod server_member_copy;
    #[path = "server_move.rs"]
    mod server_move;
    #[path = "servers_document.rs"]
    mod servers_document;
    #[path = "servers_operations.rs"]
    mod servers_operations;
    #[path = "workspace_service.rs"]
    mod workspace_service;
}
