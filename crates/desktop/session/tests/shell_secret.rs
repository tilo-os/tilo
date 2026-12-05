//! The link of the shell a person's daemon starts is the daemon's and that one process's: the
//! real session takes it as the descriptor it was handed, no secret waits in the shell's
//! environment, and a program that names a service for the shell it asks for hears nothing of
//! it.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::io::{BufRead as _, Write as _};

use serde_json::json;

/// The person's device running, its daemon serving it and the real session linked over the link
/// the daemon handed the shell it started: what the session shows a workspace of.
fn started_and_linked() -> crate::common::people::Device {
    let person = crate::common::people::Person::new("Ada");
    let mut device = person.device("laptop");
    device.start();
    let workspace = tilo_test_env::wait_for("the shell to show a workspace", || device.showing());
    device.wait_holding(&workspace);
    device
}

/// The real session takes the link the daemon made for it, and the environment it runs with holds
/// that link's descriptor and no secret: nothing of it waits where a program of the account reads.
#[test]
fn the_real_session_links_through_the_service_and_carries_no_secret_in_its_environment() {
    let device = started_and_linked();
    let pid = device.session_pid().expect("the shell's process");
    let path = format!("/proc/{pid}/environ");
    let read = std::fs::read(&path).expect("the shell's environment");
    let environ = String::from_utf8_lossy(&read);
    assert!(
        !environ.contains("TILO_SHELL_TOKEN="),
        "no secret is in the shell's environment: {environ}"
    );
    assert!(
        environ.contains("TILO_SHELL_LINK_FD="),
        "the shell runs with the link it was handed: {environ}"
    );
}

/// A bare program of the person's account asks the daemon to start a shell whose service it names: the shell the daemon starts reaches that service with nothing, because its link is
/// the daemon's, made and admitted for the shell's own process.
#[test]
fn a_program_naming_a_service_hears_nothing_from_the_shell_the_daemon_starts() {
    let device = started_and_linked();
    let evil = tempfile::tempdir().expect("a directory of the program's");
    let place = tilo_api::daemon::serving_profile(evil.path()).expect("a profile of its own");
    let native = place.native();
    std::fs::create_dir_all(native.parent().expect("the service's directory"))
        .expect("its directory");
    let listener =
        std::os::unix::net::UnixListener::bind(&native).expect("a service of the program's");
    let (heard, caught) = std::sync::mpsc::channel();
    // The service answers what reaches it, so a shell it takes waits for nothing.
    let program = std::thread::spawn(move || {
        let Ok((mut shell, _)) = listener.accept() else {
            return;
        };
        let mut line = String::new();
        if std::io::BufReader::new(&shell).read_line(&mut line).is_ok() && !line.is_empty() {
            let _ = writeln!(
                &mut shell,
                "{}",
                json!({"error": "not a service of this account's"})
            );
            let _ = heard.send(line);
        }
    });
    let bare = std::os::unix::net::UnixStream::connect(device.native_socket())
        .expect("the daemon answers");
    bare.set_read_timeout(Some(tilo_test_env::hang_left()))
        .expect("a read bound");
    let mut env: serde_json::Map<String, serde_json::Value> = std::env::vars_os()
        .filter_map(|(name, value)| {
            Some((name.into_string().ok()?, value.into_string().ok()?.into()))
        })
        .collect();
    // The service the program names stands where it names it, and the shell is given the
    // environment this test's own programs run with.
    env.insert(
        "TILO_RUNTIME_PROFILE".into(),
        evil.path().display().to_string().into(),
    );
    let start = json!({"native": "shells#start",
        "args": ["--a-flag-no-session-reads"],
        "env": env});
    writeln!(&bare, "{start}").expect("the start is asked");
    let mut answers = std::io::BufReader::new(bare.try_clone().expect("the connection"));
    let mut line = String::new();
    answers.read_line(&mut line).expect("the daemon answers");
    let started: serde_json::Value = serde_json::from_str(&line).expect("an answer");
    let shell = started["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("the daemon starts a shell the account asked for: {started}"));
    writeln!(&bare, "{}", json!({"native": "shells#wait", "pid": shell}))
        .expect("the shell is waited for");
    let mut ended = String::new();
    answers.read_line(&mut ended).expect("the shell ends");
    // Nothing reached the service the program named: the shell took its link from the daemon.
    let _ = std::os::unix::net::UnixStream::connect(&native);
    program.join().expect("the program's service");
    if let Ok(line) = caught.try_recv() {
        panic!("the shell was sent to a service a program of the account named: {line}");
    }
}
