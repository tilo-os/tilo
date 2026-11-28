//! The lock follows the person across their own devices. This device's real session, with its
//! lock screen, runs on its daemon; the person's laptop beside it on the same network and their
//! office computer elsewhere say their sessions in the record of the person's devices, as their
//! own daemons write them there. Locking the laptop locks this device; the office computer
//! unlocking does not unlock it, since it is not nearby; the laptop unlocking does. A lock the
//! person takes here is said in the record for their other devices to follow.

#![cfg(target_os = "linux")]
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "test fixtures: a failed step is the assertion, and the session outlives every \
              call made into it"
)]

use std::time::{Duration, Instant};

use tilo_compositor::OutputConfig;
use tilo_session::daemon_fixture::TestDaemon;
use tilo_session::platform::fabric::{DeviceAbout, DeviceKind, FabricCapabilities};
use tilo_session::surfaces::Surface;
use tilo_session::{Options, Session};
use tilo_workspace_service::workspaces::person_workspace::devices::OwnerSession;
use tilo_workspace_service::workspaces::person_workspace::wake::{
    Ipv4Subnet, WakeInterfaceKind, WakeRoute,
};

/// A password the session can check: the lock this device follows is one the person can lift.
struct Sesame;

impl tilo_session::unlock::PasswordVerifier for Sesame {
    fn verify(&self, _user: &str, password: &str) -> tilo_session::unlock::Verdict {
        if password == "sesame" {
            tilo_session::unlock::Verdict::Unlocks
        } else {
            tilo_session::unlock::Verdict::Wrong
        }
    }
}

/// The 32 bytes that name `device` in the record of the person's devices.
fn owner_id(device: &str) -> [u8; 32] {
    let mut raw = [0; 32];
    raw[..device.len()].copy_from_slice(device.as_bytes());
    raw
}

/// An interface on the network `last` octet names, 192.168.`last`.0/24.
fn on_network(mac: u8, last: u8) -> WakeRoute {
    WakeRoute {
        mac: [0x02, 0, 0, 0, 0, mac],
        kind: WakeInterfaceKind::WiFi,
        magic_packet: false,
        subnet: Some(Ipv4Subnet {
            network: [192, 168, last, 0],
            prefix: 24,
        }),
    }
}

/// Keep `device` in the person's record as `label`, on the network `network` names.
fn keep(daemon: &TestDaemon, device: [u8; 32], label: &str, route: WakeRoute) {
    let cert = daemon.certifying(device, label);
    daemon.keeping(
        &cert,
        &DeviceAbout {
            label: label.into(),
            kind: DeviceKind::Laptop,
            capabilities: FabricCapabilities::default(),
        },
        &[],
    );
    daemon.keeping_routes(&cert, &[route]);
}

/// Now, as the record keeps a time.
fn now_ms() -> i64 {
    i64::try_from(tilo_clock::unix_now_ms()).expect("a time the record keeps")
}

/// The person's session on another device, locked or not by them at `at`.
fn said(locked: bool, at: i64) -> OwnerSession {
    OwnerSession {
        locked,
        changed_ms: at,
        active_ms: at,
        using: !locked,
    }
}

/// Step `session` until `done` holds.
#[track_caller]
fn until(session: &mut Session, what: &str, mut done: impl FnMut(&mut Session) -> bool) {
    let deadline = tilo_test_env::hang_deadline();
    while !done(session) {
        assert!(Instant::now() < deadline, "{what}");
        session.step(Duration::from_millis(50)).expect("step");
    }
}

/// Step `session` for `long`, as the passes that would follow a change go by.
fn run_for(session: &mut Session, long: Duration) {
    let end = Instant::now() + long;
    while Instant::now() < end {
        session.step(Duration::from_millis(50)).expect("step");
    }
}

#[test]
fn a_lock_follows_the_person_and_an_unlock_only_from_a_device_nearby() {
    let _settled = tilo_ui_base::motion::testing::settled();
    let mut home = tilo_test_env::TestHome::new().expect("a home");
    let daemon = TestDaemon::start();
    daemon.serve_identity(&mut home);
    daemon.found_person_workspace();
    let local = daemon.certificate();
    daemon.keeping(
        &local,
        &DeviceAbout {
            label: "This computer".into(),
            kind: DeviceKind::Laptop,
            capabilities: FabricCapabilities::default(),
        },
        &[],
    );
    daemon.keeping_routes(&local, &[on_network(1, 10)]);
    let (laptop, office) = (owner_id("laptop"), owner_id("office"));
    keep(&daemon, laptop, "Laptop", on_network(2, 10));
    keep(&daemon, office, "Office", on_network(3, 20));
    daemon.set_online([local.device_public_key, laptop, office]);
    let person = local.user_public_key;
    let mut session = crate::common::headless_on(
        &[OutputConfig::new("HEADLESS-1", 1280, 800)],
        Options {
            person: hex::encode(person),
            state: Some(home.state().to_path_buf()),
            shell_link: Some(daemon.shell_link()),
            user: "ada".to_owned(),
            verifier: std::sync::Arc::new(Sesame),
            collab: false,
            surfaces: vec![
                Surface::new(
                    "lock",
                    tilo_test_env::sibling_binary("tilo-lock-screen", "tilo-lock-screen"),
                )
                .lock(),
            ],
            ..Options::default()
        },
    );
    // This device says its own session once it reads the record: unlocked.
    until(&mut session, "this device says its session", |_| {
        daemon
            .session_of(local.device_public_key)
            .is_some_and(|said| !said.locked && said.active_ms > 0)
    });
    assert!(!session.compositor().locked());

    // The person locks their laptop: this device, which they are not using after that, locks too.
    let locked_at = now_ms();
    daemon.saying_session(laptop, said(true, locked_at));
    until(
        &mut session,
        "the laptop's lock is followed here",
        |session| session.compositor().locked(),
    );
    until(&mut session, "its lock screen comes up", |session| {
        session.surfaces().running("lock")
    });
    // A lock followed from another device is not said as the person's own here, so it spreads no
    // further.
    until(&mut session, "this device says it is locked", |_| {
        daemon
            .session_of(local.device_public_key)
            .is_some_and(|said| said.locked && said.changed_ms == 0)
    });

    // The office computer is unlocked: it is on another network, so this device stays locked.
    daemon.saying_session(office, said(false, locked_at + 1_000));
    run_for(&mut session, Duration::from_secs(2));
    assert!(
        session.compositor().locked(),
        "an unlock on a device that is not nearby does not unlock this one"
    );

    // The laptop beside it is unlocked: this device was in use when it followed the lock, so it
    // unlocks too.
    daemon.saying_session(laptop, said(false, locked_at + 2_000));
    until(
        &mut session,
        "the laptop's unlock is followed here",
        |session| !session.compositor().locked(),
    );
    until(&mut session, "this device says it is unlocked", |_| {
        daemon
            .session_of(local.device_public_key)
            .is_some_and(|said| !said.locked && said.changed_ms > locked_at)
    });

    // The person locks this device themselves: the record says their lock, which the laptop and
    // the office computer follow.
    let before = now_ms();
    session
        .invoke(
            tilo_session::SESSION_RESOURCE,
            "lock",
            &serde_json::Map::new(),
        )
        .expect("the person locks this device");
    until(&mut session, "the person's lock here", |session| {
        session.compositor().locked()
    });
    until(&mut session, "the record says the person locked it", |_| {
        daemon
            .session_of(local.device_public_key)
            .is_some_and(|said| said.locked && said.changed_ms >= before)
    });
}
