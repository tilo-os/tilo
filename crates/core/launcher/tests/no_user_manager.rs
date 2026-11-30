//! A launch on a machine with no systemd user manager and no user bus — a server or a container.
//!
//! An app's connector starts there, in the cgroup the launcher shares, rather than failing on a
//! manager and a bus that are not there. `busctl` is hidden where the machine has one, so the
//! launch is the image's own case: no `busctl`, no session bus, no login's user manager.

use std::path::Path;
use std::process::Command;

use tilo_test_env::{SpawnUnderEnvLock, TestHome};

use crate::support::{bwrap, hello_payload};

/// The in-tree `hello` fixture's manifest, declaring the one outside origin a connector is started
/// for (`--tilolang-connector imap`).
const MANIFEST: &str = r#"
[package]
id = "com.example.hello"
version = "0.0.0"
kind = "app"

[publisher]
identity = "ed25519:0000000000000000000000000000000000000000000000000000000000000000"

[entrypoint]
bin = "bin/hello"
origins = ["imap"]

[sandbox]
namespaces = []
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"
"#;

/// The launcher `run` of the connector for the `hello` fixture, in `home`'s runtime directory: one
/// with no systemd user manager and no user bus, and with `busctl` hidden where this machine has it.
fn connector_launch(home: &TestHome, manifest: &Path, payload: &Path) -> std::process::Output {
    let launcher = tilo_test_env::package_binary!("tilo-launcher");
    // A mount namespace sees no `busctl` at all, as the image has none: the file is replaced by a
    // character device where the machine has one, and is already absent where it has not.
    let hide_busctl = Path::new("/usr/bin/busctl").exists();
    let mut command = if hide_busctl {
        let mut command = Command::new(bwrap());
        command.args([
            "--dev-bind",
            "/",
            "/",
            "--bind",
            "/dev/null",
            "/usr/bin/busctl",
        ]);
        command.arg(&launcher);
        command
    } else {
        Command::new(&launcher)
    };
    command
        .args(["run", "--manifest"])
        .arg(manifest)
        .args(["--payload-root"])
        .arg(payload)
        .args([
            "--workspace-id",
            "workspace-a",
            "--app-id",
            "com.example.hello",
            "--tilolang-connector",
            "imap",
        ])
        // No bus of any kind is there to reach a user manager over: the runtime directory this
        // launch keeps its sockets in (`home`) holds no `systemd/private` either.
        .env("XDG_RUNTIME_DIR", home.runtime())
        .env_remove("DBUS_SESSION_BUS_ADDRESS")
        .env_remove("DBUS_SYSTEM_BUS_ADDRESS");
    tilo_test_env::launch_env(&mut command);
    command.output_locked().expect("start tilo-launcher")
}

/// A connector launched with no `busctl` and no D-Bus starts the app's own program, and the launch
/// says nothing of a session scope it could not join: a machine with no user manager takes the
/// no-session path, as the app host's launches do.
#[test]
fn a_connector_starts_on_a_machine_with_no_bus_or_user_manager() {
    let payload = hello_payload();
    let home = TestHome::new().expect("a test home");
    let manifest = home.root().join("manifest.toml");
    std::fs::write(&manifest, MANIFEST).expect("write the manifest");

    let output = connector_launch(&home, &manifest, payload);
    let said = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "the connector's app started and ended as it ended: {:?}\n{said}",
        output.status
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("hello"),
        "the app's own program ran: {:?}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        !said.contains("session scope") && !said.contains("busctl"),
        "a machine with no user manager takes the no-session path silently: {said}"
    );
}
