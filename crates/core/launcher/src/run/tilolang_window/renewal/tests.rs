use super::*;
use crate::launch_hold;
use crate::run::tilolang_window::{page_connection, tests::browser_manifest};
use std::io::{Read as _, Write as _};
use std::os::fd::AsFd as _;
use std::process::Command;
use tilo_test_env::{DiesWithTheTest as _, SpawnUnderEnvLock as _};

const CHILD: &str = "TILO_TEST_BROWSER_LAUNCHER";

/// Run the launcher's side in another process so the native listener can
/// distinguish a connection it opened from one made in the session.
#[test]
fn browser_launcher() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    launch_hold::wait_on_stdin().unwrap();
    let mut lifetime = tilo_socket::Stream::from(launch_hold::take_window_link().unwrap());
    lifetime
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let browser = browser_manifest();
    let page = page_connection(Some(&browser), false).unwrap().unwrap();
    // An otherwise valid control socket made here has the wrong peer.
    let (_other, wrong_peer) = packet::pair().unwrap();
    assert!(start(Some(wrong_peer), Some(&browser), Some(&page), false).is_none());
    let worker = start(
        launch_hold::take_window_link(),
        Some(&browser),
        Some(&page),
        false,
    )
    .expect("the Browser launch received its native connection");
    lifetime.write_all(b"1").unwrap();
    assert_eq!(lifetime.read(&mut [0]).unwrap(), 0);
    drop(worker);
}

#[test]
fn page_renewal_uses_the_original_launcher_and_a_new_stream_each_time() {
    let home = tilo_test_env::runtime_tempdir().unwrap();
    let socket = tilo_paths::xdg::service_socket_in(home.path(), NATIVE_SERVICE);
    std::fs::create_dir_all(socket.parent().unwrap()).unwrap();
    let listener = tilo_socket::bind(&socket).unwrap();
    let (mut lifetime, child_lifetime) = tilo_socket::pair().unwrap();
    lifetime
        .set_read_timeout(Some(tilo_test_env::hang_bound()))
        .unwrap();
    let (control, launcher) = packet::pair().unwrap();
    let mut command = Command::new(std::env::current_exe().unwrap());
    command
        .args([
            "--exact",
            "run::tilolang_window::renewal::tests::browser_launcher",
            "--test-threads=1",
        ])
        .env(CHILD, "1")
        .env("XDG_RUNTIME_DIR", home.path())
        .dies_with_the_test();
    let hold = launch_hold::install(&mut command).unwrap();
    let mut child = command.spawn_locked().unwrap();
    drop(command);
    hold.release_with_links(&[child_lifetime.as_fd(), launcher.as_fd()])
        .unwrap();
    drop((child_lifetime, launcher));
    lifetime.read_exact(&mut [0]).unwrap();
    // Each connection must already be waiting when its descriptor arrives.
    listener.set_nonblocking(true).unwrap();
    let pid = rustix::process::Pid::from_child(&child);
    let accept = || {
        let (peer, _) = listener.accept().unwrap();
        assert_eq!(socket_peercred(&peer).unwrap().pid, pid);
        peer.set_read_timeout(Some(tilo_test_env::hang_bound()))
            .unwrap();
        peer
    };
    drop(accept());
    // A cancelled request never causes an extra connection.
    let (cancelled, reply) = packet::pair().unwrap();
    drop(cancelled);
    Request { reply }.send(&control).unwrap();
    for byte in [7, 43] {
        let mut line = tilo_socket::Stream::from(renew_page_connection(&control).unwrap());
        let mut peer = accept();
        line.write_all(&[byte]).unwrap();
        let mut received = [0];
        peer.read_exact(&mut received).unwrap();
        assert_eq!(received, [byte]);
        drop(line);
        assert_eq!(peer.read(&mut received).unwrap(), 0, "the launcher let go");
    }
    assert!(listener.accept().is_err());
    drop(listener);
    assert!(renew_page_connection(&control).is_err());
    drop(lifetime);
    assert!(child.wait().unwrap().success());
    assert!(renew_page_connection(&control).is_err());
}

#[test]
fn page_renewal_needs_the_original_browser_grant() {
    let browser = browser_manifest();
    let mut other = browser.clone();
    other.package_id = "com.example.reader".into();
    let mut limited = browser.clone();
    limited.capabilities.clear();
    let (line, _peer) = tilo_socket::pair().unwrap();
    let service = ResolvedService {
        name: NATIVE_SERVICE.into(),
        host: line.into(),
        child_fd: 17,
    };
    for (app, initial, disabled) in [
        (None, Some(&service), false),
        (Some(&other), Some(&service), false),
        (Some(&limited), Some(&service), false),
        (Some(&browser), None, false),
        (Some(&browser), Some(&service), true),
    ] {
        let (control, launcher) = packet::pair().unwrap();
        assert!(start(Some(launcher), app, initial, disabled).is_none());
        assert!(renew_page_connection(&control).is_err());
    }
}

#[test]
fn a_late_page_connection_has_no_recipient_on_the_next_request() {
    let (control, launcher) = packet::pair().unwrap();
    set_socket_timeout(&launcher, Timeout::Recv, Some(tilo_test_env::hang_bound())).unwrap();
    assert!(request(&control, Duration::from_millis(1)).is_err());
    let expired = Request::receive(&launcher).unwrap().unwrap();
    let next = tilo_rt::spawn_thread("browser-native-test", move || {
        renew_page_connection(&control)
    })
    .unwrap();
    let current = Request::receive(&launcher).unwrap().unwrap();
    let (stale, _peer) = tilo_socket::pair().unwrap();
    assert!(
        Answer {
            line: Some(stale.into())
        }
        .send(&expired.reply)
        .is_err()
    );
    Answer { line: None }.send(&current.reply).unwrap();
    assert_eq!(
        next.join().unwrap().unwrap_err().kind(),
        io::ErrorKind::NotConnected
    );
}
