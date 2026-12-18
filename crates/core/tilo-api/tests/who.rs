//! Logging this computer in with a ticket, as `tilo login` does: the wait at this endpoint
//! follows the daemon's call until the person answers it.

use tilo_api::daemon::who::log_in;
use tilo_device_identity::IdentityPaths;
use tilo_device_identity::fixture::{DeviceDaemon, Login};

/// A code in the form `tilo device add` prints it, and the daemon below answers.
const CODE: &str = "tilo1thecode";

/// This account's computer, whose daemon answers a login with `login`.
#[expect(
    clippy::expect_used,
    reason = "a test's own machine that cannot be made is the test's setup failing"
)]
fn machine(login: Login) -> (tilo_test_env::TestHome, DeviceDaemon) {
    let mut home = tilo_test_env::TestHome::new().expect("a machine of this test's own");
    home.env()
        .remove("TILO_RUNTIME_PROFILE")
        .remove("TILO_IDENTITY_ROOT");
    let paths = IdentityPaths::under(home.root().join("device"));
    let daemon = DeviceDaemon::logging_in(&paths, login, false).expect("the daemon's socket");
    (home, daemon)
}

/// The login ends with the person's answer, after the daemon reported them still deciding:
/// logged in once they approve it, and their words once they decline it.
#[test]
fn a_login_ends_with_the_persons_answer() {
    let (home, daemon) = machine(Login::Pending);
    let who = log_in(CODE, "Codex", "the desk").expect("the person approved the login");
    assert_eq!(who.device, daemon.device_key());
    let home_device = who.home.expect("the login enters a workspace");
    assert_eq!(home_device.cert.device_public_key, daemon.device_key());
    assert_eq!(who.person, Some(home_device.cert.user_public_key));
    drop((home, daemon));

    let (home, daemon) = machine(Login::PendingRefused(
        "your person did not add this computer",
    ));
    let why = log_in(CODE, "Codex", "the desk").expect_err("the person declined the login");
    assert_eq!(why, "your person did not add this computer");
    drop((home, daemon));
}

#[test]
fn adding_a_device_before_sign_in_grants_no_workspace_access() {
    let (_home, daemon) = machine(Login::BeforeSignIn);
    let who = log_in(CODE, "Codex", "the desk").expect("the device was added");
    assert_eq!(who.device, daemon.device_key());
    assert!(who.claimed);
    assert!(who.person.is_none());
    assert!(who.home.is_none());
}

/// Stop after receiving the account lookup, before a login can be submitted. A retry
/// against the live daemon must still follow the person's approval.
#[test]
fn a_login_interrupted_during_account_lookup_can_be_retried() {
    use std::io::BufRead as _;

    let (mut home, daemon) = machine(Login::Pending);
    let socket = home.root().join("stopping.sock");
    let listener = tilo_files::native::socket::bind(&socket).expect("the stopping daemon");
    home.env().set("TILO_DAEMON_OWN", &socket);
    let stopping = std::thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a login connection");
        let mut request = String::new();
        std::io::BufReader::new(stream)
            .read_line(&mut request)
            .expect("the account request");
        serde_json::from_str::<serde_json::Value>(&request).expect("a JSON request")
    });
    let why = log_in(CODE, "Codex", "the desk").expect_err("the daemon stopped");
    assert_eq!(
        stopping.join().expect("the last request")["native"],
        "account#who"
    );
    assert!(why.contains("Try again"), "{why}");

    home.env().remove("TILO_DAEMON_OWN");
    let who = log_in(CODE, "Codex", "the desk").expect("the person approved the retry");
    assert_eq!(who.device, daemon.device_key());
    assert!(who.home.is_some());
}
