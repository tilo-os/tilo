//! A seat's link is the one process it was admitted for: never a later process at its pid,
//! whether the daemon still holds the link or reads it back after a restart.
#![cfg(any(target_os = "linux", target_os = "macos"))]

use super::*;

const PERSON: [u8; 32] = [7; 32];

/// The seats of a daemon keeping its profile in `dir`.
fn seats(dir: &std::path::Path) -> Seats {
    let keys = tilo_device_identity::IdentityPaths::under(dir.join("identity"));
    let (key, _) = tilo_device_identity::persist::load_or_create_device_key(&keys).unwrap();
    let place = tilo_device_identity::login::Place::at(dir.join("login"), keys);
    let own = own_account();
    let admission: &'static Admission = Box::leak(Box::new(Admission::new(own, false)));
    let device = DeviceOnly::at(key, place, dir.join("profile"), own);
    Seats::new(admission, device, Peer::of)
}

/// This process, pinned as the other end of a connection it made to itself.
fn own() -> peer::Pinned {
    let (ours, _theirs) = tilo_socket::pair().unwrap();
    peer::Pinned::of(&ours).unwrap()
}

/// The process `pid` pinned by a pidfd, as a connection from it would be.
#[cfg(target_os = "linux")]
fn pin(pid: u32) -> peer::Pinned {
    use std::os::fd::FromRawFd as _;
    // SAFETY: pidfd_open takes a pid and flags and returns a new descriptor or -1.
    let raw = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    let fd = i32::try_from(raw)
        .ok()
        .filter(|fd| *fd >= 0)
        .expect("pidfd_open");
    // SAFETY: pidfd_open returned a new descriptor nothing else owns.
    peer::Pinned::from_pidfd(unsafe { std::os::fd::OwnedFd::from_raw_fd(fd) }).unwrap()
}

/// A shell that ends once the test ends it.
#[cfg(target_os = "linux")]
fn shell() -> std::process::Child {
    use tilo_test_env::SpawnUnderEnvLock as _;

    std::process::Command::new("sleep")
        .arg("600")
        .spawn_locked()
        .unwrap()
}

/// The link held for a shell is its own while it runs, and nobody's once it ended: a process
/// that later runs at its pid, or any other, is refused the person.
#[cfg(target_os = "linux")]
#[test]
fn a_held_link_is_its_process_alone_while_it_runs() {
    let dir = tempfile::tempdir().unwrap();
    let seats = seats(dir.path());
    let uid = own_account();
    let mut shell = shell();
    let linked = pin(shell.id());
    seats.record_person(uid, linked.pid(), &linked, PERSON, true);
    assert_eq!(
        seats.seated_person(uid, linked.pid(), &linked),
        Some(PERSON)
    );

    // Another program of the account asks to link again as that person: it is its account.
    let other = pin(std::process::id());
    let account = Admitted::Device;
    let asked = (uid, other.pid(), &other);
    assert_eq!(seats.seat_admits(asked, PERSON, account), account);

    // The shell is killed. A process at its pid later (here: one whose entry the ended shell's
    // link was moved to) is never that seat.
    shell.kill().unwrap();
    shell.wait().unwrap();
    assert_eq!(
        seats.seated_person(uid, linked.pid(), &linked),
        None,
        "a killed shell"
    );
    let held = seats
        .links
        .lock_recover()
        .remove(&(uid, linked.pid()))
        .unwrap();
    seats.links.lock_recover().insert((uid, other.pid()), held);
    assert_eq!(
        seats.seated_person(uid, other.pid(), &other),
        None,
        "a reused pid"
    );
}

/// A seat kept for the next daemon names its process, never its start: the same process is
/// admitted again by a daemon started after it, while a record of the shape that named a start
/// (readable or, under `ProtectProc=invisible`, `null`), or one naming another process at the
/// same pid, admits nothing.
#[test]
fn a_kept_seat_names_its_process_and_never_its_start() {
    let dir = tempfile::tempdir().unwrap();
    let uid = own_account();
    let own = own();
    let Some(process) = own.process() else {
        // Only a Linux kernel without pidfs names no process, and keeps no seat at all.
        #[cfg(not(target_os = "linux"))]
        panic!("macOS names every peer by its audit token");
        let seats = seats(dir.path());
        seats.remember_seat(uid, own.pid(), &own, PERSON).unwrap();
        assert_eq!(seats.recorded_seat(uid, own.pid(), &own), None);
        return;
    };
    seats(dir.path())
        .remember_seat(uid, own.pid(), &own, PERSON)
        .unwrap();
    let restarted = seats(dir.path());
    assert_eq!(
        restarted.recorded_seat(uid, own.pid(), &own),
        Some(PERSON),
        "the same process, after a restart"
    );

    let record = restarted.seat_record(uid, own.pid()).unwrap();
    let write = |fields: Value| std::fs::write(&record, fields.to_string()).unwrap();
    let start = crate::apps::process_start_time(own.pid());
    for start in [json!(start), Value::Null] {
        write(json!({"uid": uid, "pid": own.pid(), "start": start, "person": hex::encode(PERSON)}));
        assert_eq!(
            restarted.recorded_seat(uid, own.pid(), &own),
            None,
            "a start: {start}"
        );
    }
    // A later process at this pid: the kernel's number for it is another, whatever this boot
    // gave the one before.
    let later = format!("{process}0");
    write(json!({"uid": uid, "pid": own.pid(), "process": later, "person": hex::encode(PERSON)}));
    assert_eq!(
        restarted.recorded_seat(uid, own.pid(), &own),
        None,
        "another process at this pid"
    );
    // On Linux, the number of a real process that has ended.
    #[cfg(target_os = "linux")]
    {
        let mut ended = shell();
        let before = pin(ended.id()).process().unwrap();
        ended.kill().unwrap();
        ended.wait().unwrap();
        assert_ne!(before, process);
        write(
            json!({"uid": uid, "pid": own.pid(), "process": before, "person": hex::encode(PERSON)}),
        );
        assert_eq!(
            restarted.recorded_seat(uid, own.pid(), &own),
            None,
            "an ended process"
        );
    }
}
