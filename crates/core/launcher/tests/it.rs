// One test binary instead of one per file; #[path] keeps the files in place.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::string_slice,
    clippy::arithmetic_side_effects,
    clippy::panic,
    clippy::unreachable,
    reason = "in a test these are the assertion, not a hazard"
)]

#[path = "bus_filters.rs"]
mod bus_filters;
#[path = "egress_proxy.rs"]
mod egress_proxy;
#[path = "launcher_smoke.rs"]
mod launcher_smoke;
#[cfg(target_os = "linux")]
#[path = "no_user_manager.rs"]
mod no_user_manager;
#[path = "sandbox_environment.rs"]
mod sandbox_environment;
#[cfg(target_os = "linux")]
#[path = "script_entrypoint.rs"]
mod script_entrypoint;
#[path = "support.rs"]
mod support;
#[cfg(target_os = "linux")]
#[path = "system_view.rs"]
mod system_view;
#[cfg(target_os = "linux")]
#[path = "tilolang_process_confinement.rs"]
mod tilolang_process_confinement;
#[path = "workspace_confinement.rs"]
mod workspace_confinement;

#[cfg(target_os = "linux")]
#[path = "netproxy.rs"]
mod netproxy;
