#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]
// One test binary instead of one per file: each tests/*.rs linked the whole
// dependency graph separately. Files stay where they are; #[path] pulls them
// in as modules (`pub`, so what each file exported stays exported). nextest
// still runs each test in its own process.

#[path = "catalogue_selection.rs"]
pub mod catalogue_selection;
#[path = "daemon_fixture.rs"]
pub mod daemon_fixture;
#[path = "package_file.rs"]
pub mod package_file;
#[path = "registry_fixture.rs"]
pub mod registry_fixture;
mod registry_recovery;
#[path = "repo_cli.rs"]
pub mod repo_cli;
#[path = "runtime_fetch.rs"]
pub mod runtime_fetch;
#[path = "update_latency.rs"]
pub mod update_latency;
#[path = "version_index.rs"]
pub mod version_index;

#[path = "installer/it.rs"]
pub mod installer;
