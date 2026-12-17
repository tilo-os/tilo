//! `pam_tilo` loaded by the real libpam from a service file in a temporary
//! directory, talking to a stand-in for `tilo-authd`: what it asks, what it
//! sends, what the person sees and what the stack makes of the answer.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    reason = "a failed unwrap or index in a test is its assertion"
)]

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::io::{BufRead as _, BufReader, Write as _};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use tilo_test_env::SpawnUnderEnvLock as _;

const PAM_SUCCESS: c_int = 0;
const PAM_PERM_DENIED: c_int = 6;
const PAM_AUTH_ERR: c_int = 7;
const PAM_AUTHINFO_UNAVAIL: c_int = 9;
const PAM_MAXTRIES: c_int = 11;
const PAM_AUTHTOK_ERR: c_int = 20;
const PAM_PROMPT_ECHO_OFF: c_int = 1;
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;

#[repr(C)]
struct PamMessage {
    msg_style: c_int,
    msg: *const c_char,
}

#[repr(C)]
struct PamResponse {
    resp: *mut c_char,
    resp_retcode: c_int,
}

type ConvFn =
    extern "C" fn(c_int, *mut *const PamMessage, *mut *mut PamResponse, *mut c_void) -> c_int;

#[repr(C)]
struct PamConv {
    conv: ConvFn,
    appdata_ptr: *mut c_void,
}

type StartConfdir = unsafe extern "C" fn(
    *const c_char,
    *const c_char,
    *const PamConv,
    *const c_char,
    *mut *mut c_void,
) -> c_int;
type Phase = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;
type End = unsafe extern "C" fn(*mut c_void, c_int) -> c_int;

struct Libpam {
    start_confdir: StartConfdir,
    authenticate: Phase,
    chauthtok: Phase,
    open_session: Phase,
    getenvlist: GetEnvList,
    end: End,
}

type GetEnvList = unsafe extern "C" fn(*mut c_void) -> *mut *mut c_char;

fn libpam() -> Libpam {
    // SAFETY: loading the system's libpam; the handle is kept for the
    // process's life.
    let handle = unsafe { libc::dlopen(c"libpam.so.0".as_ptr(), libc::RTLD_NOW) };
    assert!(!handle.is_null(), "libpam.so.0 is not installed");
    let sym = |name: &CStr| {
        // SAFETY: a live handle and a NUL-terminated name.
        let ptr = unsafe { libc::dlsym(handle, name.as_ptr()) };
        assert!(!ptr.is_null(), "libpam has no {name:?}");
        ptr
    };
    // SAFETY: each symbol has the signature Linux-PAM documents.
    unsafe {
        Libpam {
            start_confdir: std::mem::transmute::<*mut c_void, StartConfdir>(sym(
                c"pam_start_confdir",
            )),
            authenticate: std::mem::transmute::<*mut c_void, Phase>(sym(c"pam_authenticate")),
            chauthtok: std::mem::transmute::<*mut c_void, Phase>(sym(c"pam_chauthtok")),
            open_session: std::mem::transmute::<*mut c_void, Phase>(sym(c"pam_open_session")),
            getenvlist: std::mem::transmute::<*mut c_void, GetEnvList>(sym(c"pam_getenvlist")),
            end: std::mem::transmute::<*mut c_void, End>(sym(c"pam_end")),
        }
    }
}

/// The person at the screen: answers each prompt in turn and notes what
/// they were shown.
#[derive(Default)]
struct Person {
    answers: VecDeque<String>,
    prompts: Vec<String>,
    errors: Vec<String>,
    infos: Vec<String>,
}

extern "C" fn converse(
    count: c_int,
    messages: *mut *const PamMessage,
    responses: *mut *mut PamResponse,
    appdata: *mut c_void,
) -> c_int {
    // SAFETY: appdata is the `Mutex<Person>` the test passed to pam_start.
    let person = unsafe { &*appdata.cast::<Mutex<Person>>() };
    let mut person = person.lock().unwrap();
    let n = usize::try_from(count).unwrap();
    // SAFETY: libpam frees the array and each answer with free().
    let out = unsafe { libc::calloc(n, std::mem::size_of::<PamResponse>()) }.cast::<PamResponse>();
    for i in 0..n {
        // SAFETY: libpam passes `count` messages.
        let message = unsafe { &**messages.add(i) };
        // SAFETY: each message text is NUL-terminated.
        let text = unsafe { CStr::from_ptr(message.msg) }
            .to_string_lossy()
            .into_owned();
        match message.msg_style {
            PAM_PROMPT_ECHO_OFF | 2 => {
                person.prompts.push(text);
                let answer = CString::new(person.answers.pop_front().unwrap_or_default()).unwrap();
                // SAFETY: `out` has room for `count` responses.
                unsafe {
                    (*out.add(i)).resp = libc::strdup(answer.as_ptr());
                }
            }
            PAM_ERROR_MSG => person.errors.push(text),
            PAM_TEXT_INFO => person.infos.push(text),
            _ => {}
        }
    }
    drop(person);
    // SAFETY: the out-pointer libpam passed.
    unsafe { *responses = out };
    PAM_SUCCESS
}

/// A stand-in for tilo-authd: answers each request with `answer` and keeps
/// what it was asked.
struct Daemon {
    socket: PathBuf,
    requests: Arc<Mutex<Vec<Value>>>,
}

impl Daemon {
    fn start(dir: &Path, answer: impl Fn(&Value) -> Value + Send + Sync + 'static) -> Self {
        let socket = dir.join("socket");
        let listener = UnixListener::bind(&socket).unwrap();
        let requests = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { return };
                let mut writer = stream.try_clone().unwrap();
                for line in BufReader::new(stream).lines() {
                    let Ok(line) = line else { break };
                    let request: Value = serde_json::from_str(&line).unwrap();
                    let reply = answer(&request);
                    seen.lock().unwrap().push(request);
                    writeln!(writer, "{reply}").unwrap();
                }
            }
        });
        Self { socket, requests }
    }

    fn requests(&self) -> Vec<Value> {
        self.requests.lock().unwrap().clone()
    }
}

/// The module as libpam loads it. Cargo leaves the cdylib beside the test
/// binary's directory; where the test binaries run from an archive,
/// `TILO_PAM_TILO_MODULE` names the one built for them.
fn module() -> PathBuf {
    let module = std::env::var_os("TILO_PAM_TILO_MODULE").map_or_else(
        || {
            let exe = std::env::current_exe().unwrap();
            exe.parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("libpam_tilo.so")
        },
        PathBuf::from,
    );
    assert!(module.exists(), "{} was not built", module.display());
    module
}

struct Outcome {
    status: c_int,
    person: Person,
}

/// Run one PAM phase of a service whose stack is `lines`, with `@MODULE@`
/// and `@SOCKET@` filled in, for `user`.
fn run(
    dir: &Path,
    socket: &Path,
    lines: &str,
    user: &str,
    answers: &[&str],
    phase: fn(&Libpam) -> Phase,
) -> Outcome {
    run_service(
        dir,
        socket,
        &[("test", lines)],
        "test",
        user,
        answers,
        phase,
    )
}

/// Run one PAM phase of `service`, with every file of `files` in the
/// configuration directory.
fn run_service(
    dir: &Path,
    socket: &Path,
    files: &[(&str, &str)],
    service: &str,
    user: &str,
    answers: &[&str],
    phase: fn(&Libpam) -> Phase,
) -> Outcome {
    let confdir = dir.join("pam.d");
    std::fs::create_dir_all(&confdir).unwrap();
    for (name, lines) in files {
        let stack = lines
            .replace("@MODULE@", &module().display().to_string())
            .replace("@SOCKET@", &socket.display().to_string());
        std::fs::write(confdir.join(name), stack).unwrap();
    }

    let pam = libpam();
    let person = Mutex::new(Person {
        answers: answers.iter().map(|a| (*a).to_owned()).collect(),
        ..Person::default()
    });
    let conv = PamConv {
        conv: converse,
        appdata_ptr: std::ptr::from_ref(&person).cast_mut().cast(),
    };
    let service = CString::new(service).unwrap();
    let user = CString::new(user).unwrap();
    let confdir_c = CString::new(confdir.display().to_string()).unwrap();
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid strings and conversation, and an out-pointer.
    let rc = unsafe {
        (pam.start_confdir)(
            service.as_ptr(),
            user.as_ptr(),
            &raw const conv,
            confdir_c.as_ptr(),
            &raw mut handle,
        )
    };
    assert_eq!(rc, PAM_SUCCESS, "pam_start_confdir");
    // SAFETY: a handle from pam_start.
    let status = unsafe { (phase(&pam))(handle, 0) };
    // SAFETY: ends the handle started above.
    unsafe { (pam.end)(handle, status) };
    Outcome {
        status,
        person: person.into_inner().unwrap(),
    }
}

fn authenticate(pam: &Libpam) -> Phase {
    pam.authenticate
}

fn chauthtok(pam: &Libpam) -> Phase {
    pam.chauthtok
}

/// The shipped shape: the daemon's answer is final, and so is its silence;
/// only someone it does not know is left to the rest of the stack (here, a
/// module that accepts anything).
const SIGN_IN: &str = "\
auth [success=done ignore=ignore default=die] @MODULE@ socket=@SOCKET@
auth required pam_permit.so
";

fn verify_answer(answer: Value) -> impl Fn(&Value) -> Value + Send + Sync + 'static {
    move |request| {
        assert_eq!(request["op"], "verify");
        answer.clone()
    }
}

#[test]
fn the_right_secret_signs_in_after_one_prompt() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), verify_answer(json!({"ok": true})));
    let out = run(
        dir.path(),
        &daemon.socket,
        SIGN_IN,
        "ada",
        &["123456"],
        authenticate,
    );
    assert_eq!(out.status, PAM_SUCCESS);
    assert_eq!(out.person.prompts.len(), 1);
    assert_eq!(
        daemon.requests(),
        [json!({"op": "verify", "user": "ada", "secret": "123456"})]
    );
}

/// One sign-in per row: what the daemon answers about the secret, who asked
/// and what was typed, then the status the stack ends on and, where the row
/// names it, the one thing the person is told. Each row was a test of its own
/// and is named as that test was.
#[test]
fn the_daemons_answer_to_a_secret_is_the_answer_of_the_stack() {
    struct Row {
        case: &'static str,
        answer: Value,
        user: &'static str,
        typed: &'static str,
        status: c_int,
        told: Option<&'static str>,
    }
    let rows = [
        Row {
            // The module after it must not get a say.
            case: "a_wrong_secret_is_final_and_says_how_many_tries_are_left",
            answer: json!({"ok": false, "error": "wrong", "tries_left": 4, "retry_in_s": 7200}),
            user: "ada",
            typed: "000000",
            status: PAM_AUTH_ERR,
            told: Some("That isn't it. 4 tries left before a wait."),
        },
        Row {
            case: "a_locked_out_tpm_says_when_to_try_again",
            answer: json!({"ok": false, "error": "locked-out", "tries_left": 0, "retry_in_s": 7200}),
            user: "ada",
            typed: "123456",
            status: PAM_MAXTRIES,
            told: Some(
                "Too many tries. The next try is possible in 120 min, or use the recovery key.",
            ),
        },
        Row {
            case: "asking_about_someone_else_is_refused",
            answer: json!({"ok": false, "error": "not-permitted"}),
            user: "bob",
            typed: "123456",
            status: PAM_PERM_DENIED,
            told: None,
        },
        Row {
            case: "a_daemon_that_cannot_answer_leaves_no_old_password_check_behind_it",
            answer: json!({"ok": false, "error": "unavailable"}),
            user: "ada",
            typed: "123456",
            status: PAM_AUTHINFO_UNAVAIL,
            told: None,
        },
        Row {
            case: "someone_the_daemon_does_not_know_is_left_to_the_rest_of_the_stack",
            answer: json!({"ok": false, "error": "not-enrolled"}),
            user: "ldap-user",
            typed: "x",
            status: PAM_SUCCESS,
            told: None,
        },
    ];
    for row in rows {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), verify_answer(row.answer));
        let out = run(
            dir.path(),
            &daemon.socket,
            SIGN_IN,
            row.user,
            &[row.typed],
            authenticate,
        );
        assert_eq!(out.status, row.status, "{}", row.case);
        if let Some(told) = row.told {
            assert_eq!(out.person.errors, [told], "{}", row.case);
        }
    }
}

/// One phase of a stack per row, with no daemon behind the socket: the stack
/// cannot answer, and nobody is asked for anything first. Each row was a test
/// of its own and is named as that test was.
#[test]
fn without_the_daemon_nothing_is_asked_and_nothing_else_answers() {
    struct Row {
        case: &'static str,
        stack: &'static str,
        phase: fn(&Libpam) -> Phase,
    }
    let rows = [
        Row {
            case: "without_the_daemon_nothing_else_checks_a_secret_and_nothing_is_asked",
            stack: SIGN_IN,
            phase: authenticate,
        },
        Row {
            case: "without_the_daemon_no_old_password_is_changed_either",
            stack: PASSWORD,
            phase: chauthtok,
        },
    ];
    for row in rows {
        let dir = tempfile::tempdir().unwrap();
        let out = run(
            dir.path(),
            &dir.path().join("no-such-socket"),
            row.stack,
            "ada",
            &[],
            row.phase,
        );
        assert_eq!(out.status, PAM_AUTHINFO_UNAVAIL, "{}", row.case);
        assert!(
            out.person.prompts.is_empty(),
            "{}: the module asked before knowing it could check",
            row.case
        );
    }
}

const GREETER: &str = "\
auth sufficient @MODULE@ socket=@SOCKET@ boot_sign_in=test
auth [success=done ignore=ignore default=die] @MODULE@ socket=@SOCKET@
";

#[test]
fn the_boot_sign_in_starts_the_session_without_asking_again() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), |request| {
        assert_eq!(request["op"], "claim-boot-sign-in");
        json!({"ok": true})
    });
    let out = run(
        dir.path(),
        &daemon.socket,
        GREETER,
        "ada",
        &[],
        authenticate,
    );
    assert_eq!(out.status, PAM_SUCCESS);
    assert!(out.person.prompts.is_empty());
    assert_eq!(
        daemon.requests(),
        [json!({"op": "claim-boot-sign-in", "user": "ada"})]
    );
}

#[test]
fn without_a_boot_sign_in_the_greeter_asks_for_the_secret() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), |request| match request["op"].as_str() {
        Some("claim-boot-sign-in") => json!({"ok": false, "error": "no-boot-sign-in"}),
        Some("verify") => json!({"ok": true}),
        other => panic!("unexpected {other:?}"),
    });
    let out = run(
        dir.path(),
        &daemon.socket,
        GREETER,
        "ada",
        &["123456"],
        authenticate,
    );
    assert_eq!(out.status, PAM_SUCCESS);
    assert_eq!(out.person.prompts.len(), 1);
    assert_eq!(daemon.requests().len(), 2);
}

const PASSWORD: &str = "\
password [success=done ignore=ignore default=die] @MODULE@ socket=@SOCKET@
password required pam_permit.so
";

#[test]
fn changing_the_secret_proves_the_current_one_and_asks_for_the_new_one_twice() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), |request| match request["op"].as_str() {
        Some("status") => json!({"ok": true, "enrolled": true, "factors": ["password"]}),
        Some("set-secret") => json!({"ok": true}),
        other => panic!("unexpected {other:?}"),
    });
    let out = run(
        dir.path(),
        &daemon.socket,
        PASSWORD,
        "ada",
        &["123456", "2468", "2468"],
        chauthtok,
    );
    assert_eq!(out.status, PAM_SUCCESS, "{:?}", out.person.errors);
    assert_eq!(out.person.prompts.len(), 3);
    let set: Vec<Value> = daemon
        .requests()
        .into_iter()
        .filter(|r| r["op"] == "set-secret")
        .collect();
    assert_eq!(
        set,
        [json!({"op": "set-secret", "user": "ada", "current": "123456", "new": "2468"})]
    );
}

#[test]
fn a_new_secret_too_weak_for_a_machine_without_a_tpm_is_refused_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), |request| match request["op"].as_str() {
        Some("status") => json!({"ok": true, "enrolled": true, "factors": ["password"]}),
        Some("set-secret") => json!({"ok": false, "error": "weak-secret"}),
        other => panic!("unexpected {other:?}"),
    });
    let out = run(
        dir.path(),
        &daemon.socket,
        PASSWORD,
        "ada",
        &["correct horse battery staple", "1234", "1234"],
        chauthtok,
    );
    assert_eq!(out.status, PAM_AUTHTOK_ERR);
    assert_eq!(out.person.errors.len(), 1);
    assert!(out.person.errors[0].contains("has to be longer"));
}

#[test]
fn someone_still_on_the_old_password_changes_it_in_the_rest_of_the_stack() {
    let dir = tempfile::tempdir().unwrap();
    let daemon = Daemon::start(dir.path(), |request| {
        assert_eq!(request["op"], "status", "nothing but a status question");
        json!({"ok": true, "enrolled": false})
    });
    let out = run(dir.path(), &daemon.socket, PASSWORD, "ada", &[], chauthtok);
    assert_eq!(out.status, PAM_SUCCESS);
    assert!(out.person.prompts.is_empty());
}

/// The services the image ships, as libpam reads them from /etc/pam.d.
const SHIPPED: [(&str, &str); 5] = [
    (
        "tilo-auth",
        include_str!("../../../../os/etc/pam.d/tilo-auth"),
    ),
    ("greetd", include_str!("../../../../os/etc/pam.d/greetd")),
    (
        "tilo-unlock",
        include_str!("../../../../os/etc/pam.d/tilo-unlock"),
    ),
    (
        "polkit-1",
        include_str!("../../../../os/etc/pam.d/polkit-1"),
    ),
    ("sudo", include_str!("../../../../os/etc/pam.d/sudo")),
];

/// The surfaces that authenticate a person.
const SURFACES: [&str; 4] = ["greetd", "tilo-unlock", "polkit-1", "sudo"];

/// What authselect makes of password-auth and system-auth on the image:
/// `pam_tilo`'s answer is final, and nothing behind it accepts anyone here.
const DISTRO_AUTH: &str = "\
auth [success=done ignore=ignore default=die] @MODULE@ socket=@SOCKET@
auth required pam_deny.so
account required pam_permit.so
password required pam_permit.so
session required pam_permit.so
";

/// The shipped services with this build's module and the test daemon's
/// socket, and fprintd's module replaced by one that only says it was asked.
fn shipped() -> Vec<(&'static str, String)> {
    let mut files: Vec<(&'static str, String)> = SHIPPED
        .iter()
        .map(|(name, text)| {
            let text = text
                .replace("pam_tilo.so", "@MODULE@ socket=@SOCKET@")
                .replace("pam_fprintd.so", "pam_echo.so fingerprint-offered");
            (*name, text)
        })
        .collect();
    files.push(("password-auth", DISTRO_AUTH.to_owned()));
    files.push(("system-auth", DISTRO_AUTH.to_owned()));
    files
}

fn run_shipped(dir: &Path, socket: &Path, service: &str, answers: &[&str]) -> Outcome {
    let files = shipped();
    let files: Vec<(&str, &str)> = files.iter().map(|(n, t)| (*n, t.as_str())).collect();
    run_service(dir, socket, &files, service, "ada", answers, authenticate)
}

/// A daemon for a person whose key is or is not held, with no boot sign-in
/// waiting, who types the right secret.
fn signed_in(held: bool) -> impl Fn(&Value) -> Value + Send + Sync + 'static {
    move |request| match request["op"].as_str() {
        Some("key-held") => json!({"ok": true, "key_held": held}),
        Some("claim-boot-sign-in") => json!({"ok": false, "error": "no-boot-sign-in"}),
        Some("verify") => json!({"ok": true}),
        other => panic!("unexpected {other:?}"),
    }
}

fn ops(daemon: &Daemon) -> Vec<String> {
    daemon
        .requests()
        .iter()
        .map(|r| r["op"].as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn every_surface_takes_its_authentication_from_the_one_service() {
    for surface in SURFACES {
        let text = SHIPPED.iter().find(|(name, _)| *name == surface).unwrap().1;
        for line in text.lines().map(str::trim) {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let Some(phase) = fields.first().map(|f| f.trim_start_matches('-')) else {
                continue;
            };
            if !matches!(phase, "auth" | "account" | "password") {
                continue;
            }
            // The keyring hook only reads the secret tilo-auth accepted.
            if fields[1..] == ["optional", "pam_gnome_keyring.so"] {
                continue;
            }
            assert!(
                matches!(fields[1], "substack" | "include") && fields[2] == "tilo-auth",
                "{surface}: `{line}` decides who signs in outside tilo-auth"
            );
        }

        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), signed_in(false));
        let out = run_shipped(dir.path(), &daemon.socket, surface, &["123456"]);
        assert_eq!(out.status, PAM_SUCCESS, "{surface}");
        assert_eq!(
            daemon.requests().last().unwrap(),
            &json!({"op": "verify", "user": "ada", "secret": "123456"}),
            "{surface}"
        );
    }
}

#[test]
fn the_lock_screen_offers_a_fingerprint_while_the_key_is_held() {
    for surface in ["tilo-unlock", "polkit-1", "sudo"] {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), signed_in(true));
        let out = run_shipped(dir.path(), &daemon.socket, surface, &["123456"]);
        assert_eq!(out.status, PAM_SUCCESS, "{surface}");
        assert_eq!(out.person.infos, ["fingerprint-offered"], "{surface}");
        // The stand-in reads as a matching finger, so no secret is asked.
        assert!(
            out.person.prompts.is_empty(),
            "{surface}: {:?}",
            out.person.prompts
        );
        assert_eq!(ops(&daemon), ["key-held"], "{surface}");
    }
}

#[test]
fn no_fingerprint_at_the_greeter_after_boot_or_once_the_key_is_gone() {
    for surface in ["greetd", "tilo-unlock", "polkit-1", "sudo"] {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), signed_in(false));
        let out = run_shipped(dir.path(), &daemon.socket, surface, &["123456"]);
        assert_eq!(out.status, PAM_SUCCESS, "{surface}");
        assert!(
            out.person.infos.is_empty(),
            "{surface}: {:?}",
            out.person.infos
        );
        let expected: &[&str] = if surface == "greetd" {
            &["claim-boot-sign-in", "key-held", "verify"]
        } else {
            &["key-held", "verify"]
        };
        assert_eq!(ops(&daemon), expected, "{surface}");
    }
}

#[test]
fn without_the_daemon_no_fingerprint_is_offered() {
    let dir = tempfile::tempdir().unwrap();
    let out = run_shipped(
        dir.path(),
        &dir.path().join("no-daemon"),
        "tilo-unlock",
        &["x"],
    );
    assert!(out.person.infos.is_empty(), "{:?}", out.person.infos);
    assert_ne!(out.status, PAM_SUCCESS);
}

#[test]
fn the_boot_sign_in_belongs_to_the_greeter_alone() {
    for surface in ["tilo-unlock", "polkit-1", "sudo"] {
        let dir = tempfile::tempdir().unwrap();
        let daemon = Daemon::start(dir.path(), signed_in(false));
        let out = run_shipped(dir.path(), &daemon.socket, surface, &["123456"]);
        assert_eq!(out.status, PAM_SUCCESS, "{surface}");
        assert!(
            !ops(&daemon).iter().any(|op| op == "claim-boot-sign-in"),
            "{surface} may not start a session from the boot sign-in"
        );
    }
}

/// `line` written on `stream` with `fd` beside it, as the daemon answers a sign-in.
fn send_with(stream: &std::os::unix::net::UnixStream, line: &[u8], fd: c_int) {
    use std::os::fd::AsRawFd as _;
    let mut control = [0_u64; 4];
    let mut part = libc::iovec {
        iov_base: line.as_ptr().cast_mut().cast(),
        iov_len: line.len(),
    };
    // SAFETY: an all-zero msghdr is a valid empty one, filled below with live buffers.
    let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
    message.msg_iov = &raw mut part;
    message.msg_iovlen = 1;
    message.msg_control = control.as_mut_ptr().cast();
    // SAFETY: the space one descriptor takes.
    message.msg_controllen = unsafe { libc::CMSG_SPACE(4) } as usize;
    // SAFETY: the control space holds one header and its descriptor.
    unsafe {
        let header = libc::CMSG_FIRSTHDR(&raw const message);
        (*header).cmsg_level = libc::SOL_SOCKET;
        (*header).cmsg_type = libc::SCM_RIGHTS;
        (*header).cmsg_len = libc::CMSG_LEN(4) as usize;
        libc::CMSG_DATA(header).cast::<c_int>().write_unaligned(fd);
    }
    // SAFETY: the message built above.
    let sent = unsafe { libc::sendmsg(stream.as_raw_fd(), &raw const message, 0) };
    assert_eq!(usize::try_from(sent).unwrap(), line.len());
}

/// A sign-in's session gets the connection the daemon answered the sign-in with, as a display
/// manager that forks and execs the session hands it on (greetd keeps every descriptor it does
/// not close): open in the session it execs, named by number in its environment, and no secret
/// anywhere in that environment, which any process of the account may read, whatever the
/// daemon's answer says. The daemon's answer here names a one-use secret too, as daemons once
/// answered, and nothing of it reaches the session.
#[test]
#[expect(
    clippy::too_many_lines,
    reason = "a sign-in, the session it execs and what that session holds, read top to bottom"
)]
fn a_sign_in_hands_its_session_the_daemons_connection_and_no_secret() {
    use std::io::Read as _;
    let dir = tempfile::tempdir().unwrap();
    let seats = dir.path().join("native.sock");
    let listener = UnixListener::bind(&seats).unwrap();
    let secret = "5e".repeat(32);
    let (mut ours, theirs) = std::os::unix::net::UnixStream::pair().unwrap();
    let answering = {
        let secret = secret.clone();
        std::thread::spawn(move || {
            use std::os::fd::AsRawFd as _;
            let (stream, _) = listener.accept().unwrap();
            let mut line = String::new();
            BufReader::new(&stream).read_line(&mut line).unwrap();
            let asked: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(asked["params"]["arguments"]["path"], "seats#signed-in");
            let said = json!({"person": "ab".repeat(32), "shell": true, "token": secret});
            let answer = json!({"jsonrpc": "2.0", "id": 1, "result": {
                "content": [{"type": "text", "text": format!("ok\n{said}")}],
                "isError": false}});
            send_with(
                &stream,
                format!("{answer}\n").as_bytes(),
                theirs.as_raw_fd(),
            );
        })
    };
    // The account this test runs as signs in, as the session's account does.
    let uid = std::os::unix::fs::MetadataExt::uid(&std::fs::metadata("/proc/self").unwrap());
    // SAFETY: getpwuid of this process's own uid; the entry is read before any other call.
    let user = unsafe {
        let entry = libc::getpwuid(uid);
        assert!(!entry.is_null(), "this test's account has no name");
        CStr::from_ptr((*entry).pw_name)
            .to_string_lossy()
            .into_owned()
    };
    let confdir = dir.path().join("pam.d");
    std::fs::create_dir_all(&confdir).unwrap();
    std::fs::write(
        confdir.join("greeter"),
        format!(
            "session required {} seats={}\n",
            module().display(),
            seats.display()
        ),
    )
    .unwrap();
    let pam = libpam();
    let person = Mutex::new(Person::default());
    let conv = PamConv {
        conv: converse,
        appdata_ptr: std::ptr::from_ref(&person).cast_mut().cast(),
    };
    let (service, user_c) = (c"greeter", CString::new(user).unwrap());
    let confdir_c = CString::new(confdir.display().to_string()).unwrap();
    let mut handle: *mut c_void = std::ptr::null_mut();
    // SAFETY: valid strings and conversation, and an out-pointer.
    let rc = unsafe {
        (pam.start_confdir)(
            service.as_ptr(),
            user_c.as_ptr(),
            &raw const conv,
            confdir_c.as_ptr(),
            &raw mut handle,
        )
    };
    assert_eq!(rc, PAM_SUCCESS, "pam_start_confdir");
    // SAFETY: a handle from pam_start.
    assert_eq!(unsafe { (pam.open_session)(handle, 0) }, PAM_SUCCESS);
    answering.join().unwrap();
    // The session's environment, as the display manager execs it with.
    let mut env = Vec::new();
    // SAFETY: libpam answers a NULL-terminated list of NUL-terminated strings, each the caller's.
    unsafe {
        let list = (pam.getenvlist)(handle);
        assert!(!list.is_null(), "pam_getenvlist");
        let mut at = list;
        while !(*at).is_null() {
            env.push(CStr::from_ptr(*at).to_string_lossy().into_owned());
            libc::free((*at).cast());
            at = at.add(1);
        }
        libc::free(list.cast());
    }
    // The display manager's worker forks and execs the session, keeping its descriptors.
    let mut session = std::process::Command::new("/bin/bash")
        .arg("-c")
        .arg(r#"printf 'the session holds it' >&"$TILO_SHELL_LINK_FD"; exec sleep 30"#)
        .env_clear()
        .envs(env.iter().filter_map(|pair| pair.split_once('=')))
        .spawn_locked()
        .unwrap();
    // Any process of the account reads the session's environment once it runs: no secret is in
    // it.
    let comm = format!("/proc/{}/comm", session.id());
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while std::fs::read_to_string(&comm).unwrap_or_default() != "sleep\n" {
        assert!(
            std::time::Instant::now() < deadline,
            "the session never ran"
        );
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    let environ = std::fs::read(format!("/proc/{}/environ", session.id())).unwrap();
    let environ = String::from_utf8_lossy(&environ);
    ours.set_read_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    let mut held = [0; 20];
    let read = ours.read_exact(&mut held);
    session.kill().unwrap();
    session.wait().unwrap();
    // SAFETY: ends the handle started above.
    unsafe { (pam.end)(handle, PAM_SUCCESS) };
    assert!(
        !environ.contains(&secret),
        "the session's environment holds a secret: {environ}"
    );
    assert!(
        environ
            .split('\0')
            .any(|pair| pair.starts_with("TILO_SHELL_LINK_FD=")),
        "the session's environment names no connection: {environ}"
    );
    read.expect("the session holds the connection the daemon answered");
    assert_eq!(&held, b"the session holds it");
}
