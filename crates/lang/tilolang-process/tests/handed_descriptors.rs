//! The service sockets the launcher hands an app process at fixed numbers are its own: a program
//! the process starts, such as the language server its held connections run for the code editor,
//! finds none of them.

use std::os::fd::AsRawFd as _;
use std::os::unix::fs::PermissionsExt as _;
use std::os::unix::process::CommandExt as _;
use std::time::{Duration, Instant};

use runtime_portal::origin_connector;
use runtime_portal::session_services::fd_env;
use tilo_test_env::SpawnUnderEnvLock as _;

/// The slots the launcher hands the identity and clipboard services at, beside the origin
/// connector's socket ([`origin_connector::CHILD_FD`]).
const IDENTITY_FD: i32 = 31;
const CLIPBOARD_FD: i32 = 38;

#[test]
fn a_language_server_the_held_connections_start_inherits_no_service_socket() {
    let root = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    std::fs::create_dir(&project).unwrap();
    // The language server: it writes what its shell holds open into the project and ends.
    let tools = root.path().join("tools");
    std::fs::create_dir(&tools).unwrap();
    let server = tools.join("rust-analyzer");
    std::fs::write(
        &server,
        "#!/bin/sh\nls -l /proc/$$/fd > fds.part && mv fds.part fds\n",
    )
    .unwrap();
    std::fs::set_permissions(&server, std::fs::Permissions::from_mode(0o755)).unwrap();

    // The sockets the launcher hands the code editor's connection process, at the numbers it
    // hands them at, named by the variables it sets.
    let (session, origin) = origin_connector::pair().unwrap();
    let (_identity, identity) = std::os::unix::net::UnixStream::pair().unwrap();
    let (_clipboard, clipboard) = std::os::unix::net::UnixStream::pair().unwrap();
    let handed = [
        (origin.as_raw_fd(), origin_connector::CHILD_FD),
        (identity.as_raw_fd(), IDENTITY_FD),
        (clipboard.as_raw_fd(), CLIPBOARD_FD),
    ];
    let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_tilolang-process"));
    command
        .env_clear()
        .env("PATH", format!("{}:/usr/bin:/bin", tools.display()))
        .env(origin_connector::ORIGIN_ENV, "lsp")
        .env(
            fd_env(origin_connector::SERVICE),
            origin_connector::CHILD_FD.to_string(),
        )
        .env(fd_env("identity"), IDENTITY_FD.to_string())
        .env(fd_env("clipboard"), CLIPBOARD_FD.to_string())
        .stdin(std::process::Stdio::null());
    // SAFETY: dup2 alone runs between fork and exec; it leaves each slot open across the exec,
    // as the launcher's placement does.
    unsafe {
        command.pre_exec(move || {
            for (source, target) in handed {
                if libc::dup2(source, target) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
            }
            Ok(())
        });
    }
    let mut process = command.spawn_locked().unwrap();
    drop((origin, identity, clipboard));

    // An instance attaches and opens a language server on the project.
    let (instance, connector) = origin_connector::connection().unwrap();
    origin_connector::send_attachment(&session, &connector).unwrap();
    drop(connector);
    assert_eq!(
        origin_connector::heard_ready(&session).unwrap(),
        Some(1),
        "the connection process comes up"
    );
    let client = tilolang_tilo::held::Client::over(instance.into()).unwrap();
    // The stand-in ends without answering, so the open itself fails; what it saw is in its file.
    let _ = client.ask(tilolang_tilo::held::Ask::Open {
        kind: "lsp".to_owned(),
        key: "project".to_owned(),
        ask: serde_json::json!({ "language": "rust", "root": project }).to_string(),
    });
    let written = project.join("fds");
    let until = Instant::now() + Duration::from_secs(10);
    while !written.exists() {
        assert!(Instant::now() < until, "the language server was started");
        std::thread::yield_now();
    }
    let held = std::fs::read_to_string(&written).unwrap();
    drop((client, session));
    let _ = process.kill();
    let _ = process.wait();

    assert!(held.contains("pipe:"), "the server holds its pipes: {held}");
    assert!(
        !held.contains("socket:"),
        "the server inherited a service socket: {held}"
    );
}
