//! `tilo-login ACCOUNT PROGRAM [ARGS...]`: sign ACCOUNT in through greetd's PAM stack and run
//! PROGRAM as their session, the way greetd does for a person at the greeter.
//!
//! An account's session that no greeter starts (tilo-account-session@.service, a board's
//! session on its display) runs here instead of under a unit's `PAMName=`. systemd runs that
//! PAM stack in its own executor, in `init_t`, before the unit's program starts; this program is
//! labelled as a display manager's (`xdm_exec_t`), so it and the stack it runs are in greetd's
//! domain, and `pam_tilo` reaches the device's daemon exactly as a greeter's login does.
//!
//! It runs as root. The session's program runs as the account, with the account's groups, in
//! their home, with the environment the session modules set. Termination signals are passed on
//! to it; once it ended the session is closed (`pam_tilo` says the account left) and this exits
//! with its status.

use std::ffi::{CStr, CString};
use std::os::unix::process::{CommandExt as _, ExitStatusExt as _};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI32, Ordering};

use tilo_auth::pam;

/// greetd's PAM service: the modules a greeter's login runs.
const SERVICE: &str = "greetd";
const LIB: &str = "libpam.so.0";

/// The session's process, to pass termination signals on to; 0 before it started.
static SESSION: AtomicI32 = AtomicI32::new(0);
/// A termination signal that came before the session's process started, which it is sent once
/// it has.
static EARLY: AtomicI32 = AtomicI32::new(0);

extern "C" fn pass_on(signal: libc::c_int) {
    let pid = SESSION.load(Ordering::SeqCst);
    if pid > 0 {
        // SAFETY: kill is async-signal-safe.
        unsafe { libc::kill(pid, signal) };
    } else {
        EARLY.store(signal, Ordering::SeqCst);
    }
}

/// An account of this computer, as getpwnam names it.
struct Account {
    name: CString,
    uid: libc::uid_t,
    gid: libc::gid_t,
    home: String,
    shell: String,
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let (Some(account), Some(program)) = (args.next(), args.next()) else {
        eprintln!("usage: tilo-login ACCOUNT PROGRAM [ARGS...]");
        return ExitCode::from(2);
    };
    let program_args: Vec<String> = args.collect();
    match run(&account, &program, &program_args) {
        Ok(status) => ExitCode::from(status),
        Err(error) => {
            eprintln!("tilo-login: {account} was not signed in: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run(account: &str, program: &str, program_args: &[String]) -> Result<u8, String> {
    if !rustix::process::geteuid().is_root() {
        return Err("only root signs an account in".to_owned());
    }
    let account = lookup(account)?;
    let groups = groups(&account)?;
    let tty = terminal();
    let stack = pam::Stack {
        lib: LIB,
        service: SERVICE,
        confdir: None,
    };
    let user = account.name.to_string_lossy().into_owned();
    for signal in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        // SAFETY: pass_on is an extern "C" handler that only calls kill or stores an integer.
        // The session's program gets the default handling back when it execs.
        unsafe { libc::signal(signal, pass_on as *const () as libc::sighandler_t) };
    }
    pam::sign_in(&stack, &user, tty.as_deref(), |env| {
        let mut command = Command::new(program);
        command
            .args(program_args)
            .current_dir(&account.home)
            .env("USER", &user)
            .env("LOGNAME", &user)
            .env("HOME", &account.home)
            .env("SHELL", &account.shell);
        for entry in env {
            if let Some((name, value)) = entry.split_once('=') {
                command.env(name, value);
            }
        }
        let (uid, gid) = (account.uid, account.gid);
        // SAFETY: the closure runs in the forked child before exec and calls only setgroups,
        // setgid and setuid, which are async-signal-safe; the group list was read before the fork.
        unsafe {
            command.pre_exec(move || {
                if libc::setgroups(groups.len(), groups.as_ptr()) != 0
                    || libc::setgid(gid) != 0
                    || libc::setuid(uid) != 0
                {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }
        let mut child = command
            .spawn()
            .map_err(|error| format!("{program} did not start: {error}"))?;
        let pid = i32::try_from(child.id()).map_err(|_| "a process id out of range")?;
        SESSION.store(pid, Ordering::SeqCst);
        let early = EARLY.load(Ordering::SeqCst);
        if early != 0 {
            // SAFETY: kill has no preconditions.
            unsafe { libc::kill(pid, early) };
        }
        let status = child
            .wait()
            .map_err(|error| format!("the session could not be waited on: {error}"))?;
        Ok(status.code().map_or_else(
            || {
                status
                    .signal()
                    .and_then(|signal| u8::try_from(signal).ok())
                    .map_or(1, |signal| signal.saturating_add(128))
            },
            |code| u8::try_from(code).unwrap_or(1),
        ))
    })
}

fn lookup(name: &str) -> Result<Account, String> {
    let c_name = CString::new(name).map_err(|_| "an account name with a NUL")?;
    // SAFETY: an all-zero passwd is a valid out-buffer for getpwnam_r.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: a NUL-terminated name, and out-pointers to the entry, its string buffer of the
    // length given, and the result, all live for the call.
    let rc = unsafe {
        libc::getpwnam_r(
            c_name.as_ptr(),
            &raw mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut found,
        )
    };
    if rc != 0 || found.is_null() || entry.pw_dir.is_null() || entry.pw_shell.is_null() {
        return Err(format!("{name} is no account of this computer"));
    }
    // SAFETY: getpwnam_r found the entry, whose strings are NUL-terminated in `buffer`.
    let text = |field: *const libc::c_char| {
        unsafe { CStr::from_ptr(field) }
            .to_string_lossy()
            .into_owned()
    };
    Ok(Account {
        name: c_name,
        uid: entry.pw_uid,
        gid: entry.pw_gid,
        home: text(entry.pw_dir),
        shell: text(entry.pw_shell),
    })
}

/// The account's groups, its own first, as the session's process takes them.
fn groups(account: &Account) -> Result<Vec<libc::gid_t>, String> {
    let mut count: libc::c_int = 64;
    loop {
        let mut groups = vec![0; usize::try_from(count).map_err(|_| "a negative group count")?];
        // SAFETY: a NUL-terminated name and a buffer of `count` groups, which getgrouplist
        // updates to the number it has.
        let rc = unsafe {
            libc::getgrouplist(
                account.name.as_ptr(),
                account.gid,
                groups.as_mut_ptr(),
                &raw mut count,
            )
        };
        if rc >= 0 {
            groups.truncate(usize::try_from(count).map_err(|_| "a negative group count")?);
            return Ok(groups);
        }
        if usize::try_from(count).is_ok_and(|wanted| wanted <= groups.len()) {
            return Err("the account's groups could not be read".to_owned());
        }
    }
}

/// The terminal the session runs on: this program's standard input, when it is one (a seat's
/// VT, which a unit's `TTYPath=` gives it).
fn terminal() -> Option<String> {
    // SAFETY: ttyname answers a static buffer or null; it is copied at once.
    let name = unsafe { libc::ttyname(0) };
    (!name.is_null()).then(|| {
        unsafe { CStr::from_ptr(name) }
            .to_string_lossy()
            .into_owned()
    })
}
