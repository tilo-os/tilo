//! The link of the shell a person's daemon starts is the daemon's and that one process's: the
//! real session takes it as the descriptor it was handed, no secret waits in the shell's
//! environment, and a program that names a service for the shell it asks for hears nothing of
//! it, neither when the shell starts nor when it asks for another link after its own ends.

#![cfg(target_os = "linux")]
#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "test fixtures: a failed step is the assertion"
)]

use std::io::{BufRead as _, Write as _};
use std::os::unix::net::{UnixListener, UnixStream};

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
    let named: Vec<&str> = environ
        .split('\0')
        .filter(|pair| pair.starts_with("TILO_SHELL_"))
        .collect();
    assert!(
        named
            .iter()
            .all(|pair| pair.starts_with("TILO_SHELL_LINK_FD=")),
        "no secret is in the shell's environment: {named:?}"
    );
    assert!(
        environ.contains("TILO_SHELL_LINK_FD="),
        "the shell runs with the link it was handed: {environ}"
    );
}

/// A bare program of the person's account asks the daemon to start a real session, naming a
/// runtime directory of its own and the endpoint it listens at there, and naming the session's
/// own endpoint too. The session starts without that name, links through the daemon's descriptor,
/// and each ask it makes of its daemon — as it starts, and when its link ends and it asks for
/// another — goes to the daemon, never to the service the program named.
#[test]
fn a_shell_a_program_started_links_and_relinks_to_the_daemon_never_to_the_program() {
    let mut device = started_and_linked();
    let shell = device.session_pid().expect("the shell's process");
    let read = std::fs::read(format!("/proc/{shell}/environ")).expect("the shell's environment");
    let mut env: serde_json::Map<String, serde_json::Value> = read
        .split(|byte| *byte == 0)
        .filter_map(|pair| {
            let (name, value) = std::str::from_utf8(pair).ok()?.split_once('=')?;
            Some((name.to_owned(), value.into()))
        })
        .collect();
    // The session runs in a runtime directory of the program's, where the program listens as the
    // daemon a session naming no endpoint of its own would reach.
    let evil = tempfile::tempdir().expect("a directory of the program's");
    let runtime = evil.path().join("run");
    let sockets = runtime.join("tilo");
    tilo_files::native::private::directory(&sockets).expect("the program's sockets");
    let native = sockets.join(tilo_machine::DAEMON_NATIVE);
    // The program names its own service in both places a session could look for one: the runtime
    // directory it is given, and an endpoint the request names outright.
    env.remove(tilo_machine::DAEMON_PROFILE_VAR);
    env.insert(
        "XDG_RUNTIME_DIR".into(),
        runtime.display().to_string().into(),
    );
    env.insert(
        tilo_machine::DAEMON_NATIVE_VAR.into(),
        native.display().to_string().into(),
    );
    // Nor is the daemon's own endpoint the program's to place, where the session asks who its
    // account is: the daemon drops it from the environment it starts the session with.
    env.insert(
        tilo_machine::DAEMON_OWN_VAR.into(),
        native.display().to_string().into(),
    );
    let listener = UnixListener::bind(&native).expect("a service of the program's");
    listener.set_nonblocking(true).expect("a service looked at");
    // The service answers what reaches it, so a session sent to it waits for nothing.
    let nothing_asked_the_program = || {
        while let Ok((mut shell, _)) = listener.accept() {
            let _ = shell.set_read_timeout(Some(std::time::Duration::from_millis(200)));
            let mut line = String::new();
            let _ = std::io::BufReader::new(&shell).read_line(&mut line);
            if !line.is_empty() {
                let _ = writeln!(&mut shell, "{}", json!({"error": "not this account's"}));
                panic!("the shell reached the program's service: {line}");
            }
        }
    };
    let control = runtime.join("tilo-session/test-control.sock");
    let bare = UnixStream::connect(device.native_socket()).expect("the daemon answers");
    bare.set_read_timeout(Some(tilo_test_env::hang_left()))
        .expect("a read bound");
    let start = json!({"native": "shells#start",
        "args": ["--backend", "headless", "--no-x11", "--session-bus", "none",
                 "--system-bus", "none"],
        "env": env});
    writeln!(&bare, "{start}").expect("the start is asked");
    let mut answers = std::io::BufReader::new(bare.try_clone().expect("the connection"));
    let mut line = String::new();
    answers.read_line(&mut line).expect("the daemon answers");
    let started: serde_json::Value = serde_json::from_str(&line).expect("an answer");
    let pid = started["pid"]
        .as_u64()
        .unwrap_or_else(|| panic!("no shell: {started}"));
    // The session runs without the program's own endpoint: it derives that itself, as one the
    // daemon started.
    let environ = std::fs::read(format!("/proc/{pid}/environ")).expect("the shell's environment");
    assert!(
        !String::from_utf8_lossy(&environ)
            .split('\0')
            .any(|pair| pair.starts_with(&format!("{}=", tilo_machine::DAEMON_OWN_VAR))),
        "the session's own endpoint is not the program's to place"
    );
    let linked = || -> Option<bool> {
        let stream = UnixStream::connect(&control).ok()?;
        let _ = stream.set_read_timeout(Some(tilo_test_env::hang_left()));
        writeln!(&stream, "{}", json!({"op": "daemon_link"})).ok()?;
        let mut line = String::new();
        std::io::BufReader::new(stream).read_line(&mut line).ok()?;
        serde_json::from_str::<serde_json::Value>(&line)
            .ok()?
            .pointer("/answer/linked")?
            .as_bool()
    };
    let wait_linked = |what: &str, want: bool| {
        tilo_test_env::wait_for(what, || {
            nothing_asked_the_program();
            (linked() == Some(want)).then_some(())
        });
    };
    wait_linked("the shell the program started to reach the daemon", true);
    // The daemon goes away: the session's link ends, and it asks for another.
    device.stop_daemon();
    wait_linked("the shell to notice its link ended", false);
    // The daemon is back over the state it kept: the session links again, and reaches the
    // program's service never.
    device.restart_daemon();
    wait_linked("the shell to link again", true);
    nothing_asked_the_program();
}
