//! A spare tilolang window is planned with the arguments the launcher it starts takes.
//!
//! A plan that names an argument the launcher does not take makes every spare fail to start with
//! "unexpected argument", which nothing in a unit test saw until a walk did.

#![allow(
    clippy::expect_used,
    reason = "test assertions: a launcher or a plan that is not there is the failure"
)]

use std::path::{Path, PathBuf};

use tilo_app_launch::plan::{PlanContext, Planned};
use tilo_app_launch::{SessionEnvironment, Workspace};
use tilo_test_env::SpawnUnderEnvLock as _;

/// The contexts a window is planned in: the session's environment, one workspace and the
/// launcher beside this test.
fn planning<'a>(
    environment: &'a SessionEnvironment,
    workspace: &'a Workspace,
) -> (PlanContext<'a>, PathBuf) {
    let launcher = tilo_test_env::sibling_binary("launcher", "tilo-launcher");
    let context = PlanContext {
        environment,
        workspace,
        launcher: Some(PathBuf::from(&launcher)),
        identity: None,
        render_node: None,
        granted: &[],
        new_window: false,
        continuity_instance: None,
        connector: None,
    };
    (context, launcher)
}

/// The launcher's answer to the arguments a spare window is planned with: whether it takes them.
fn launcher_takes() -> bool {
    let environment = SessionEnvironment::from_process();
    let workspace = Workspace::new("7a110d00-0000-4000-8000-0000000000a1", std::env::temp_dir());
    let (context, _) = planning(&environment, &workspace);
    let planned = Planned::spare(
        &workspace.id,
        ("tilolang/0.1.0", "tilo-runtime/2026.10.1"),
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
        "the launcher takes the arguments a spare window is planned with: {} {:?}\n{}",
        planned.program.display(),
        planned.args,
        String::from_utf8_lossy(&asked.stderr)
    );
    true
}

#[test]
fn a_spare_windows_planned_arguments_are_the_launchers_own() {
    assert!(
        launcher_takes(),
        "a spare window is planned as the launcher takes it"
    );
}

/// A window opened for an app is planned with the app's manifest and payload, which the launcher
/// reads the sandbox from, and takes the launcher's own arguments.
#[test]
fn an_apps_windows_planned_arguments_are_the_launchers_own() {
    let environment = SessionEnvironment::from_process();
    let workspace = Workspace::new("7a110d00-0000-4000-8000-0000000000a2", std::env::temp_dir());
    let (context, _) = planning(&environment, &workspace);
    let planned = Planned::window(
        &workspace.id,
        ("tilolang/0.1.0", "tilo-runtime/2026.10.1"),
        (
            Path::new("/apps/so.tilo.browser/manifest.toml"),
            Path::new("/apps/so.tilo.browser"),
            "so.tilo.browser",
        ),
        &context,
    )
    .expect("the launcher is at hand");
    assert!(
        planned
            .args
            .windows(2)
            .any(|window| window[0] == "--manifest"),
        "the app's manifest is handed to the launcher: {:?}",
        planned.args
    );
    let asked = std::process::Command::new(&planned.program)
        .args(&planned.args)
        .arg("--help")
        .output_locked()
        .expect("the launcher runs");
    assert!(
        asked.status.success(),
        "the launcher takes the arguments an app's window is planned with: {} {:?}\n{}",
        planned.program.display(),
        planned.args,
        String::from_utf8_lossy(&asked.stderr)
    );
}
