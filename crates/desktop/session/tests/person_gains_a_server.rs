//! A person gains a server: a keeping server joins as one of their devices by a ticket, as a
//! machine set up with nobody at it does, and keeps their own workspace. Their records reach it,
//! its apps make the roots they keep of their own there, and a write goes both ways. Every step
//! answers within seconds, no change is left out for a number its writer gave another, none is
//! refused for naming no invoker, and no write waits on keys that never arrive.
//!
//! Both machines are the real programs, each in processes of its own: the person's computer runs
//! its daemon and their session, and the server its daemon with its server configuration, handed
//! the ticket as the `tilo.ticket` credential its start spends. Everything else is `tilo`, as a
//! person types it on either — a program of theirs, so the ticket waits for their yes, which they
//! give on their session, on the card the shell draws for it.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::significant_drop_tightening,
    clippy::too_many_lines,
    reason = "test fixtures: a failed step is the assertion, and the machines outlive every call \
              made into them"
)]

use std::os::unix::fs::PermissionsExt as _;
use std::process::Output;
use std::time::Duration;

use tilo_test_env::SpawnUnderEnvLock as _;

use crate::common::people::{Device, Person};

/// How long one step of the flow is given to answer: a step that waits on keys that never
/// arrive takes longer than this, and is the failure the test is for.
const WITHIN: Duration = Duration::from_secs(25);
/// How long the server is given to join the person and keep their workspace: from its start,
/// which files the certificate its ticket bought, to its own write answering in that workspace.
/// A join or a write waiting on keys that never arrive takes longer than this, and is the failure
/// the test is for.
const PLACING: Duration = Duration::from_secs(20);

/// What the server's own `tilo` must not read: its daemon's configuration and credential.
const SERVER_ONLY: [&str; 2] = ["TILO_SERVER_CONFIG", "CREDENTIALS_DIRECTORY"];

/// `tilo` with `args` on `device`, as its person runs it there.
fn run(device: &Device, args: &[&str]) -> Output {
    device
        .tilo(args)
        .output_locked()
        .expect("tilo runs on this machine")
}

/// A step waiting, saying at the moment it gives up what every machine warned of.
struct Waiting<'a> {
    what: &'a str,
    said: &'a dyn Fn() -> String,
}

impl std::fmt::Display for Waiting<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}\n\n{}", self.what, (self.said)())
    }
}

/// `probe`, asked again until it answers or `bound` passes: another machine's change reaches this
/// one a moment later, a machine still joining answers nothing yet, and a listing that answers at
/// once is not a listing that holds what was written.
fn wait_for<T>(
    what: &str,
    bound: Duration,
    said: &dyn Fn() -> String,
    probe: impl FnMut() -> Option<T>,
) -> T {
    tilo_test_env::wait_for_within(Waiting { what, said }, bound, probe)
}

/// `tilo` with `args` on `device`, once it answers successfully: what it printed. A step that
/// never answers says what the command last answered instead.
fn runs(device: &Device, args: &[&str], bound: Duration, said: &dyn Fn() -> String) -> String {
    let last = std::sync::Mutex::new(String::new());
    let answered = || {
        format!(
            "{}\n\nwhat it last answered:\n{}",
            said(),
            last.lock().expect("no test panics while holding this")
        )
    };
    wait_for(
        &format!("`tilo {}`", args.join(" ")),
        bound,
        &answered,
        || {
            let output = run(device, args);
            if output.status.success() {
                return Some(String::from_utf8_lossy(&output.stdout).into_owned());
            }
            *last.lock().expect("no test panics while holding this") = format!(
                "{}{}",
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            );
            None
        },
    )
}

/// What `tilo ls` of `what` on `device` shows, once it holds `needle`: a record stands before the
/// app's own actions, which are what a long listing's cursor holds, and a machine still joining
/// answers nothing yet.
fn shows(
    device: &Device,
    workspace: &str,
    what: &str,
    needle: &str,
    said: &dyn Fn() -> String,
) -> String {
    wait_for(
        &format!("`tilo ls -w {workspace} {what}` to hold {needle:?}"),
        WITHIN,
        said,
        || {
            let output = run(device, &["ls", "-w", workspace, what]);
            let listed = output
                .status
                .success()
                .then(|| String::from_utf8_lossy(&output.stdout).into_owned())?;
            listed.contains(needle).then_some(listed)
        },
    )
}

/// What a machine's log said that a person gaining a server must not: a change left out for a
/// number its writer gave another, one refused for naming no invoker, or a write waiting on keys.
const REDS: [&str; 3] = [
    "names no invoker",
    "duplicate seq",
    "the group's keys did not arrive",
];

#[test]
fn a_person_gains_a_server_and_their_records_reach_it() {
    let person = Person::new("Ada");
    // Their first computer, with Chat installed, runs their session.
    let mut computer = person.device("the person's computer");
    computer.install_chat();
    computer.start();
    let workspace = computer.daemon_workspace();

    // A server joins as one of their devices by a ticket their first computer issues: the
    // credential a machine set up with nobody at it spends at its start. The person answers the
    // card their session draws, as they would any question of theirs, and the command answers the
    // ticket as JSON while still saying where it waited.
    let printed = computer.add_device(&["--json"], WITHIN);
    let ticket = serde_json::from_str::<serde_json::Value>(printed.trim())
        .ok()
        .and_then(|answer| answer["ticket"].as_str().map(str::to_owned))
        .unwrap_or_else(|| panic!("`tilo device add --json` answers its ticket: {printed}"));
    let mut server = person.computer("the server");
    server.install_chat();
    // The configuration of a machine that keeps its person's workspaces: loopback endpoints, and
    // the relay this machine serves for a test.
    let config = server.directory().join("server.toml");
    std::fs::write(
        &config,
        format!(
            "iroh_listen = \"127.0.0.1:0\"\nweb_listen = \"127.0.0.1:0\"\npacket_relay_url = {:?}\n",
            test_server::loopback_relay().1,
        ),
    )
    .unwrap();
    let credentials = server.directory().join("credentials");
    std::fs::create_dir_all(&credentials).unwrap();
    std::fs::set_permissions(&credentials, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::write(credentials.join("tilo.ticket"), format!("{ticket}\n")).unwrap();
    server.env(SERVER_ONLY[0], &config);
    server.env(SERVER_ONLY[1], &credentials);
    server.restart_daemon();
    let said = || {
        format!(
            "the person's computer:\n{}\nthe server:\n{}",
            computer.warnings(),
            server.warnings()
        )
    };

    // The server spends its credential at its start: its person's part serves once the
    // certificate the ticket bought is filed and it keeps workspaces.
    let cert = wait_for(
        "the server's certificate, filed at its start",
        PLACING,
        &said,
        || {
            tilo_device_identity::persist::read_owner_cert(&server.identity())
                .ok()
                .flatten()
        },
    );
    assert!(
        cert.capabilities.can_own_workspaces,
        "its certificate is a server's, which keeps workspaces"
    );

    // The person's own workspace is handed to the server as the person's servers are handed every
    // workspace they keep, once it enrolled the endpoint its start signs. The server then keeps
    // it, and its own list of the person's devices reads there.
    runs(
        &server,
        &[
            "do",
            "-w",
            &workspace,
            "so.tilo.chat#new_channel",
            "name=from the server",
        ],
        PLACING,
        &said,
    );
    runs(&server, &["device", "ls"], PLACING, &said);

    // Its apps make the root Chat keeps of its own there, and the channel it made is the server's
    // own write, which reaches the person's computer.
    shows(&computer, &workspace, "chat", "from the server", &said);

    // A write by the person is theirs to read back, and reaches the server too.
    runs(
        &computer,
        &[
            "do",
            "-w",
            &workspace,
            "--in-person",
            "so.tilo.chat#new_channel",
            "name=from the person",
        ],
        WITHIN,
        &said,
    );
    shows(&computer, &workspace, "chat", "from the person", &said);
    shows(&server, &workspace, "chat", "from the person", &said);

    // Nothing was left out, refused, or waiting on keys that never arrived: not on the person's
    // computer, and not on the server, which says it keeps what was placed on it.
    for machine in [&computer, &server] {
        let log = machine.log();
        let red: Vec<&str> = REDS.into_iter().filter(|red| log.contains(red)).collect();
        assert_eq!(
            red,
            Vec::<&str>::new(),
            "{} says nothing was left out, refused or waiting on keys:\n{}",
            machine.label,
            machine.warnings()
        );
    }
    assert!(
        server.log().contains("keeps the workspaces placed on it"),
        "the server says it keeps what was placed on it:\n{}",
        server.warnings()
    );
}
