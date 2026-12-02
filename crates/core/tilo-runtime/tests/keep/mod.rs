//! What a device keeps when its machine is a server (`tilo_runtime::device::keep`).

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::panic,
    clippy::unreachable,
    clippy::large_futures,
    reason = "in a test these are the assertion, not a hazard; a scenario's futures are the size its fixtures make them, and pinning each one only moves that size onto the heap"
)]

mod common;

mod files_at_disk_speed;
mod kept_limits;
mod listed_workspaces;
mod member_list_access;
mod remote_action_routing;
mod renewed_enrollment;
mod tenant_isolation;
mod workspace_admission;
