//! The phone's window runs the shell its device holds installed, compiled when the package was
//! built, as the APK carries it: a start compiles nothing, and the window's thread never waits
//! for the shell to be read.
//!
//! The daemon reads its places from the process's environment, so this binary is one test, as
//! `launch.rs` is.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "in a test these are the assertion, not a hazard"
)]

// The server admits the phone's records through an Automerge worker: this binary is that
// worker, as the server host's own is.
tilo_automerge_isolate::test_worker!();

#[path = "common/carried.rs"]
mod carried;
mod server;
mod support;

use std::time::{Duration, Instant};

use ui::launch::LaunchArgs;

/// How long a window may take to be built: it draws the loading state while the shell is read,
/// so it never waits for the read. When the read is already done, building makes the shell's
/// view too, which is what this bounds.
const BUILT_WITHIN: Duration = Duration::from_secs(1);

/// How long the shell's first frame may take from the launch: reading an installed shell's
/// compiled packages, never compiling its sources.
const FIRST_FRAME_WITHIN: Duration = Duration::from_secs(2);

#[test]
fn the_phone_shows_its_installed_shell_without_compiling_it() {
    let _home = support::Home::new();
    // The runtime the shell runs on is the one the APK carries in itself.
    carried::declare();
    let scratch = tempfile::tempdir().unwrap();
    // What the APK carries, packed as `tilolang build --platform android` packs it for this
    // crate, and installed as its first start installs it: every package installs, the shell
    // among them.
    let carried = scratch.path().join("carried");
    let packed = tilolang_cli::package::carried_apps(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")),
        Some(&scratch.path().join("publisher.json")),
        &carried,
    )
    .unwrap();
    let refused = tilo_runtime::device::packages::install_carried_apps(&carried);
    assert!(
        refused.is_empty(),
        "the carried packages install: {refused:?}"
    );
    let installed = tilo_phone::view::bundle_of(tilolang_tilo::shell::SHELL_APP)
        .unwrap_or_else(|why| panic!("the carried shell is installed: {why}"));
    let listed = tilo_runtime::device::package_runs::verified_payload(server::NOTES);
    assert!(
        listed.is_ok() && packed.len() > 1,
        "every carried app installs, not only the shell: {listed:?}"
    );

    let launched = Instant::now();
    tilo_phone::start().expect("the phone's device starts as its launch starts it");
    let spec = ui::framework::launch_spec::<tilo_phone::Phone>();
    let args = LaunchArgs::component();
    let prepared = spec
        .prepare_hosted(&args)
        .expect("the window's records open on the device");
    let building = Instant::now();
    let component = spec
        .prepare_component(&args, prepared.context, prepared.target, prepared.restore)
        .expect("the phone's window is built");
    let mut window =
        ui::headless::Driver::from_component(component, (412, 915), prepared.runner_inputs)
            .expect("the phone's window opens");
    let built = building.elapsed();
    assert!(
        built < BUILT_WITHIN,
        "the window took {built:?} to be built: it waited for the shell"
    );

    // The shell's first frame: what a person no one signed in sees.
    loop {
        window.relayout();
        let shown = window.inspection_json().expect("the window's contents");
        if shown.contains("Sign in to Tilo") {
            break;
        }
        assert!(
            launched.elapsed() < FIRST_FRAME_WITHIN,
            "the shell's first frame took over {FIRST_FRAME_WITHIN:?}: {shown}"
        );
        std::thread::park_timeout(Duration::from_millis(10));
    }
    let first_frame = launched.elapsed();
    // The frame drawn, which is what says the launch's steps: the shell's first draw marks it
    // ([`tilo_phone::launch`]), and the line below is the one a device's log keeps.
    window
        .relayout_at((412, 915))
        .expect("a frame draws the shell's view");
    let summary = tilo_startup_metrics::summary_line("so.tilo.phone")
        .expect("the launch's steps are kept in this process");
    eprintln!(
        "the window was built in {built:?}; the shell's first frame came {first_frame:?} after the \
         launch; the process was {:?} old when the launch began; {summary}",
        tilo_phone::launch::age_at_start_ms().map(Duration::from_millis)
    );
    // Every step of the start is on the timeline, whichever of them took under the millisecond
    // the line leaves out.
    let marks: Vec<String> = tilo_startup_metrics::events()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for step in [
        "start",
        "device-start",
        "shell-read",
        "view-built",
        "first-layout",
        "first-frame",
    ] {
        assert!(
            marks.iter().any(|mark| mark == step),
            "the launch's timeline names the step {step}: {marks:?}"
        );
    }

    // What it runs is the installed package, as its bundle holds it compiled.
    let packages = tilo_phone::view::shell_packages().expect("the shell reads");
    let shown = packages.last().expect("the shell is last");
    assert_eq!(
        shown.wasm, installed.wasm,
        "the window runs the installed shell's module, not one compiled here"
    );
}
