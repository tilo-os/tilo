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
    // What the APK carries: the shell as `tilolang build` packs it, installed at first start.
    let shell = server::built("shell", scratch.path());
    let carried = scratch.path().join("carried");
    std::fs::create_dir_all(&carried).unwrap();
    // The APK names each carried package by its root, which the install holds it to.
    let bytes = std::fs::read(&shell.tapp).unwrap();
    let package =
        tilo_app_package::tapp::read(bytes.as_slice(), &mut tilo_app_package::blobs::DiscardBlobs)
            .unwrap();
    let root = hex::encode(package.meta.id.0);
    std::fs::write(carried.join(format!("{root}.tapp")), &bytes).unwrap();
    let refused = tilo_runtime::device::packages::install_carried_apps(&carried);
    assert!(
        refused.is_empty(),
        "the carried shell installs: {refused:?}"
    );
    let installed = tilolang_tilo::bundle::Bundle::read(&shell.payload).unwrap();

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
    eprintln!(
        "the window was built in {built:?}; the shell's first frame came {first_frame:?} after the launch"
    );

    // What it runs is the installed package, as its bundle holds it compiled.
    if let Err(why) = tilo_phone::view::bundle_of(tilolang_tilo::shell::SHELL_APP) {
        panic!("the phone holds no verified install of the shell: {why}");
    }
    let packages = tilo_phone::view::shell_packages().expect("the shell reads");
    let shown = packages.last().expect("the shell is last");
    assert_eq!(
        shown.wasm, installed.wasm,
        "the window runs the installed shell's module, not one compiled here"
    );
}
