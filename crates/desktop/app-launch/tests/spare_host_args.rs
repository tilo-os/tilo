//! A spare tilolang host is planned with the arguments the launcher it starts takes.
//!
//! The host's storage is no flag: the session hands the directory to the launcher with the
//! launch's release (`launch_hold::take_window_link`). A plan that names it as an argument makes
//! every spare fail to start with "unexpected argument", which nothing in a unit test saw until a
//! walk did.

#![allow(
    clippy::expect_used,
    reason = "test assertions: a launcher or a plan that is not there is the failure"
)]

use std::path::PathBuf;

use tilo_app_launch::plan::{PlanContext, Planned};
use tilo_app_launch::{SessionEnvironment, Workspace};
use tilo_test_env::SpawnUnderEnvLock as _;

/// The launcher's answer to the arguments a spare host is planned with: whether it takes them.
fn launcher_takes(host: bool) -> bool {
    let launcher = tilo_test_env::sibling_binary("launcher", "tilo-launcher");
    let environment = SessionEnvironment::from_process();
    let workspace = Workspace::new("7a110d00-0000-4000-8000-0000000000a1", std::env::temp_dir());
    let context = PlanContext {
        environment: &environment,
        workspace: &workspace,
        launcher: Some(PathBuf::from(&launcher)),
        identity: None,
        render_node: None,
        granted: &[],
        new_window: false,
        continuity_instance: None,
        connector: None,
    };
    let planned = Planned::spare(
        &workspace.id,
        ("tilolang/0.1.0", "tilo-runtime/2026.10.1"),
        host,
        &context,
    )
    .expect("the launcher is at hand");
    // The launcher parses every argument before it looks for the runtimes, and `--help` ends it
    // once it has: an argument it does not take is the only refusal this can meet.
    let asked = std::process::Command::new(&planned.program)
        .args(&planned.args)
        .arg("--help")
        .output_locked()
        .expect("the launcher runs");
    assert!(
        asked.status.success(),
        "the launcher takes the arguments a spare host is planned with: {} {:?}\n{}",
        planned.program.display(),
        planned.args,
        String::from_utf8_lossy(&asked.stderr)
    );
    true
}

#[test]
fn a_spare_hosts_planned_arguments_are_the_launchers_own() {
    assert!(
        launcher_takes(true),
        "a spare host is planned as the launcher takes it"
    );
}

#[test]
fn a_spare_windows_planned_arguments_are_the_launchers_own() {
    assert!(
        launcher_takes(false),
        "a spare window is planned as the launcher takes it"
    );
}
