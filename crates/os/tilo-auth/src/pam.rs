//! This computer's PAM stack, driven by Tilo's own programs: a password check
//! ([`authenticate`], for the lock screen) and a sign-in that opens an
//! account's session around a program ([`sign_in`], for a session no greeter
//! starts). libpam is loaded at runtime via `dlopen`.
//!
//! # Why dlopen instead of linking `-lpam`
//!
//! Linking libpam at build time needs the `libpam.so` dev symlink
//! (pam-devel). Resolving `libpam.so.0` at runtime with `dlopen` needs only
//! the shared object that ships on every PAM system. This keeps the programs
//! buildable on hosts without pam-devel and adds no compile-time system
//! dependency to the OS image.
//!
//! # The password check
//!
//! [`authenticate`] runs the standard PAM `pam_start` → `pam_authenticate`
//! → (`pam_acct_mgmt`) → `pam_end` sequence for `user` against the named
//! PAM `service`, answering the conversation's password prompt(s) with the
//! supplied `password`. It returns a coarse [`Outcome`] — never a raw PAM
//! string — so the caller (and, one layer up, the lock screen) can keep its
//! messaging non-leaky.
//!
//! `pam_unix` delegates the shadow check to the setuid `unix_chkpwd` helper,
//! so this authenticates the *invoking* user's own password without the
//! helper itself being privileged.
//!
//! # The sign-in
//!
//! [`sign_in`] runs what greetd runs for a login, without the credential
//! check (the account's session is started by the machine, not typed into a
//! greeter): `pam_start` → `pam_acct_mgmt` → `pam_setcred` →
//! `pam_open_session`, then the session itself, then `pam_close_session` →
//! `pam_setcred(DELETE)` → `pam_end`. The session modules (`pam_systemd`'s
//! logind session, `pam_tilo` telling the device's daemon who signed in) run in
//! the caller's process and domain, which is why this runs in a program of
//! its own instead of a unit's `PAMName=`.

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::path::Path;
use std::ptr;

/// The result of a verification attempt. Deliberately coarse: no PAM text
/// crosses this boundary, so nothing leaks upward.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    /// The credential authenticated (and the account is valid).
    Ok,
    /// PAM rejected the credential (wrong password / unknown user /
    /// disabled account). Maps to the non-leaky "incorrect" message.
    Denied,
    /// The check could not be carried out (library missing, symbols
    /// unresolved, conversation failure). Fail-closed: the caller must
    /// treat this as "stay locked".
    Error,
}

// PAM constants (Linux-PAM). Stable ABI values.
const PAM_SUCCESS: c_int = 0;
const PAM_CONV_ERR: c_int = 19;
/// `PAM_PROMPT_ECHO_OFF` — a hidden prompt (the password).
const PAM_PROMPT_ECHO_OFF: c_int = 1;
/// `PAM_PROMPT_ECHO_ON` — a visible prompt (some stacks echo the username).
const PAM_PROMPT_ECHO_ON: c_int = 2;
/// `PAM_ERROR_MSG` and `PAM_TEXT_INFO`: a line a module says.
const PAM_ERROR_MSG: c_int = 3;
const PAM_TEXT_INFO: c_int = 4;
/// The `PAM_TTY` item.
const PAM_TTY: c_int = 3;
const PAM_ESTABLISH_CRED: c_int = 0x0002;
const PAM_DELETE_CRED: c_int = 0x0004;
const RTLD_NOW: c_int = 0x0002;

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

type Converse = extern "C" fn(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata_ptr: *mut c_void,
) -> c_int;

#[repr(C)]
struct PamConv {
    conv: Option<Converse>,
    appdata_ptr: *mut c_void,
}

type PamHandle = *mut c_void;

// Function-pointer types for the symbols we resolve from libpam.
type PamStartFn = unsafe extern "C" fn(
    service: *const c_char,
    user: *const c_char,
    conv: *const PamConv,
    pamh: *mut PamHandle,
) -> c_int;
type PamStartConfdirFn = unsafe extern "C" fn(
    service: *const c_char,
    user: *const c_char,
    conv: *const PamConv,
    confdir: *const c_char,
    pamh: *mut PamHandle,
) -> c_int;
type PamFlagsFn = unsafe extern "C" fn(pamh: PamHandle, flags: c_int) -> c_int;
type PamEndFn = unsafe extern "C" fn(pamh: PamHandle, status: c_int) -> c_int;
type PamSetItemFn =
    unsafe extern "C" fn(pamh: PamHandle, item_type: c_int, item: *const c_void) -> c_int;
type PamGetenvlistFn = unsafe extern "C" fn(pamh: PamHandle) -> *mut *mut c_char;
type PamStrerrorFn = unsafe extern "C" fn(pamh: PamHandle, errnum: c_int) -> *const c_char;

/// Allocate the response array PAM expects (`num_msg` entries), from the C
/// allocator PAM frees it with. `None` for a malformed call or no memory.
fn responses(num_msg: c_int, msg: *mut *const PamMessage) -> Option<(*mut PamResponse, usize)> {
    if num_msg <= 0 || msg.is_null() {
        return None;
    }
    let n = usize::try_from(num_msg).ok()?;
    // SAFETY: calloc of n zeroed responses; null is checked below.
    let arr = unsafe { libc::calloc(n, std::mem::size_of::<PamResponse>()).cast::<PamResponse>() };
    (!arr.is_null()).then_some((arr, n))
}

/// Free a response array and the answers already set in it.
fn free_responses(arr: *mut PamResponse, set: usize) {
    for j in 0..set {
        // SAFETY: `j` is below the array's length, and each answer came from strdup or is null.
        let s = unsafe { &mut *arr.add(j) };
        if !s.resp.is_null() {
            unsafe { libc::free(s.resp.cast::<c_void>()) };
        }
    }
    unsafe { libc::free(arr.cast::<c_void>()) };
}

/// The password check's conversation. PAM hands us the prompt(s); for every
/// password/echo prompt we hand back a freshly `strdup`'d copy of the stored
/// password (PAM takes ownership and `free`s it). Informational and error
/// prompts get a NULL response. `appdata_ptr` points at the NUL-terminated
/// password bytes.
extern "C" fn converse(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    appdata_ptr: *mut c_void,
) -> c_int {
    if resp.is_null() {
        return PAM_CONV_ERR;
    }
    let Some((arr, n)) = responses(num_msg, msg) else {
        return PAM_CONV_ERR;
    };
    for i in 0..n {
        let m = unsafe { *msg.add(i) };
        if m.is_null() {
            continue;
        }
        let style = unsafe { (*m).msg_style };
        let slot = unsafe { &mut *arr.add(i) };
        slot.resp_retcode = 0;
        if style == PAM_PROMPT_ECHO_OFF || style == PAM_PROMPT_ECHO_ON {
            // Duplicate the password with the C allocator so PAM can free it.
            let dup = unsafe { libc::strdup(appdata_ptr as *const c_char) };
            if dup.is_null() {
                free_responses(arr, i);
                return PAM_CONV_ERR;
            }
            slot.resp = dup;
        } else {
            slot.resp = ptr::null_mut();
        }
    }
    unsafe { *resp = arr };
    PAM_SUCCESS
}

/// The sign-in's conversation: nobody is there to answer, so a prompt fails
/// the conversation, and a line a module says goes to the sign-in's log.
extern "C" fn converse_with_nobody(
    num_msg: c_int,
    msg: *mut *const PamMessage,
    resp: *mut *mut PamResponse,
    _appdata_ptr: *mut c_void,
) -> c_int {
    if resp.is_null() {
        return PAM_CONV_ERR;
    }
    let Some((arr, n)) = responses(num_msg, msg) else {
        return PAM_CONV_ERR;
    };
    for i in 0..n {
        let m = unsafe { *msg.add(i) };
        if m.is_null() {
            continue;
        }
        let (style, text) = unsafe { ((*m).msg_style, (*m).msg) };
        if style != PAM_ERROR_MSG && style != PAM_TEXT_INFO {
            free_responses(arr, 0);
            return PAM_CONV_ERR;
        }
        if !text.is_null() {
            eprintln!("{}", unsafe { CStr::from_ptr(text) }.to_string_lossy());
        }
    }
    unsafe { *resp = arr };
    PAM_SUCCESS
}

/// Resolved libpam entry points.
struct Pam {
    handle: *mut c_void,
    start: PamStartFn,
    start_confdir: Option<PamStartConfdirFn>,
    authenticate: PamFlagsFn,
    acct_mgmt: PamFlagsFn,
    setcred: PamFlagsFn,
    open_session: PamFlagsFn,
    close_session: PamFlagsFn,
    set_item: PamSetItemFn,
    getenvlist: PamGetenvlistFn,
    strerror: PamStrerrorFn,
    end: PamEndFn,
}

impl Pam {
    /// dlopen `lib` and resolve the symbols we use. `None` if the library or
    /// any symbol is missing (fail-closed at the call site). `pam_start_confdir`
    /// (Linux-PAM 1.4) is optional: only a test's own stack asks for it.
    fn load(lib: &str) -> Option<Self> {
        let libname = CString::new(lib).ok()?;
        let handle = unsafe { libc::dlopen(libname.as_ptr(), RTLD_NOW) };
        if handle.is_null() {
            return None;
        }
        // SAFETY: transmuting a resolved symbol to its known C signature.
        let resolved = unsafe {
            (|| {
                Some(Pam {
                    handle,
                    start: std::mem::transmute::<*mut c_void, PamStartFn>(sym(
                        handle,
                        b"pam_start\0",
                    )?),
                    start_confdir: sym(handle, b"pam_start_confdir\0")
                        .map(|p| std::mem::transmute::<*mut c_void, PamStartConfdirFn>(p)),
                    authenticate: flags(handle, b"pam_authenticate\0")?,
                    acct_mgmt: flags(handle, b"pam_acct_mgmt\0")?,
                    setcred: flags(handle, b"pam_setcred\0")?,
                    open_session: flags(handle, b"pam_open_session\0")?,
                    close_session: flags(handle, b"pam_close_session\0")?,
                    set_item: std::mem::transmute::<*mut c_void, PamSetItemFn>(sym(
                        handle,
                        b"pam_set_item\0",
                    )?),
                    getenvlist: std::mem::transmute::<*mut c_void, PamGetenvlistFn>(sym(
                        handle,
                        b"pam_getenvlist\0",
                    )?),
                    strerror: std::mem::transmute::<*mut c_void, PamStrerrorFn>(sym(
                        handle,
                        b"pam_strerror\0",
                    )?),
                    end: std::mem::transmute::<*mut c_void, PamEndFn>(sym(handle, b"pam_end\0")?),
                })
            })()
        };
        if resolved.is_none() {
            unsafe { libc::dlclose(handle) };
        }
        resolved
    }

    /// What PAM calls the result `rc`.
    fn says(&self, pamh: PamHandle, rc: c_int) -> String {
        // SAFETY: pam_strerror answers a static string (or null) for any code.
        let text = unsafe { (self.strerror)(pamh, rc) };
        if text.is_null() {
            format!("PAM error {rc}")
        } else {
            unsafe { CStr::from_ptr(text) }
                .to_string_lossy()
                .into_owned()
        }
    }
}

impl Drop for Pam {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe { libc::dlclose(self.handle) };
        }
    }
}

/// Resolve one non-null symbol or `None`.
unsafe fn sym(handle: *mut c_void, name: &[u8]) -> Option<*mut c_void> {
    let p = unsafe { libc::dlsym(handle, name.as_ptr().cast::<c_char>()) };
    if p.is_null() { None } else { Some(p) }
}

/// Resolve one `(pamh, flags)` entry point or `None`.
unsafe fn flags(handle: *mut c_void, name: &[u8]) -> Option<PamFlagsFn> {
    // SAFETY: every symbol asked for here has the `(pam_handle_t *, int) -> int` signature.
    unsafe { sym(handle, name).map(|p| std::mem::transmute::<*mut c_void, PamFlagsFn>(p)) }
}

/// Authenticate `user`'s `password` against the PAM `service`, loading libpam
/// from `lib` (typically `"libpam.so.0"`). Returns a coarse [`Outcome`]; no
/// PAM diagnostic text is ever surfaced.
///
/// Fail-closed: any inability to run the check (missing library, unresolved
/// symbol, invalid C strings, conversation failure) yields [`Outcome::Error`],
/// never [`Outcome::Ok`].
pub fn authenticate(lib: &str, service: &str, user: &str, password: &str) -> Outcome {
    let Some(pam) = Pam::load(lib) else {
        return Outcome::Error;
    };
    // The password must be a valid C string (no interior NUL). A NUL in a
    // password can never match a real credential, so reject as denied rather
    // than error (it is a bad credential, not a system failure).
    let (Ok(c_service), Ok(c_user), Ok(c_pass)) = (
        CString::new(service),
        CString::new(user),
        CString::new(password),
    ) else {
        return Outcome::Denied;
    };

    // Keep the password buffer alive for the whole conversation; PAM reads
    // `appdata_ptr` during `pam_authenticate`.
    let conv = PamConv {
        conv: Some(converse),
        appdata_ptr: c_pass.as_ptr().cast_mut().cast::<c_void>(),
    };
    let mut pamh: PamHandle = ptr::null_mut();
    let rc = unsafe {
        (pam.start)(
            c_service.as_ptr(),
            c_user.as_ptr(),
            &raw const conv,
            &raw mut pamh,
        )
    };
    if rc != PAM_SUCCESS || pamh.is_null() {
        return Outcome::Error;
    }

    let auth_rc = unsafe { (pam.authenticate)(pamh, 0) };
    let outcome = if auth_rc == PAM_SUCCESS {
        // Authenticated — also require the account to be valid (not expired
        // / disabled). A non-success here is still "denied", not "ok".
        let acct_rc = unsafe { (pam.acct_mgmt)(pamh, 0) };
        if acct_rc == PAM_SUCCESS {
            Outcome::Ok
        } else {
            Outcome::Denied
        }
    } else {
        Outcome::Denied
    };
    unsafe { (pam.end)(pamh, auth_rc) };
    // Ensure the password C string outlives the conversation above.
    drop(c_pass);
    outcome
}

/// The PAM stack a [`sign_in`] runs.
pub struct Stack<'a> {
    /// The libpam soname to dlopen (typically `"libpam.so.0"`).
    pub lib: &'a str,
    /// The PAM service: greetd's, so the sign-in runs the modules a greeter's login runs.
    pub service: &'a str,
    /// Where the service's file is read from instead of `/etc/pam.d`: a test's own stack.
    pub confdir: Option<&'a Path>,
}

/// Sign `user` in through `stack` and run their session: `session` is handed the environment
/// the session modules set (`NAME=value`), starts the session's program with it as the account,
/// and answers once it ended, with its status. The session is closed again whether or not
/// `session` succeeded, once its session was opened. `tty` is the terminal the session runs
/// on, if any (`PAM_TTY`, from which logind takes a seat's VT).
///
/// # Errors
/// The step that failed and what PAM said, or what `session` answered.
pub fn sign_in<T>(
    stack: &Stack<'_>,
    user: &str,
    tty: Option<&str>,
    session: impl FnOnce(&[String]) -> Result<T, String>,
) -> Result<T, String> {
    let pam = Pam::load(stack.lib).ok_or_else(|| format!("{} could not be loaded", stack.lib))?;
    let service = CString::new(stack.service).map_err(|_| "a service name with a NUL")?;
    let c_user = CString::new(user).map_err(|_| "an account name with a NUL")?;
    let conv = PamConv {
        conv: Some(converse_with_nobody),
        appdata_ptr: ptr::null_mut(),
    };
    let mut pamh: PamHandle = ptr::null_mut();
    let rc = match stack.confdir {
        None => unsafe {
            (pam.start)(
                service.as_ptr(),
                c_user.as_ptr(),
                &raw const conv,
                &raw mut pamh,
            )
        },
        Some(confdir) => {
            let start = pam
                .start_confdir
                .ok_or("this libpam reads no stack from another directory")?;
            let confdir = CString::new(confdir.as_os_str().as_encoded_bytes())
                .map_err(|_| "a directory with a NUL")?;
            unsafe {
                start(
                    service.as_ptr(),
                    c_user.as_ptr(),
                    &raw const conv,
                    confdir.as_ptr(),
                    &raw mut pamh,
                )
            }
        }
    };
    if rc != PAM_SUCCESS || pamh.is_null() {
        return Err(format!("pam_start: {}", pam.says(pamh, rc)));
    }
    let answer = signed_in(&pam, pamh, tty, session);
    let status = if answer.is_ok() {
        PAM_SUCCESS
    } else {
        PAM_CONV_ERR
    };
    unsafe { (pam.end)(pamh, status) };
    answer
}

/// The sign-in's steps on the started handle `pamh`, up to its close.
fn signed_in<T>(
    pam: &Pam,
    pamh: PamHandle,
    tty: Option<&str>,
    session: impl FnOnce(&[String]) -> Result<T, String>,
) -> Result<T, String> {
    let step = |name: &str, rc: c_int| {
        if rc == PAM_SUCCESS {
            Ok(())
        } else {
            Err(format!("{name}: {}", pam.says(pamh, rc)))
        }
    };
    if let Some(tty) = tty {
        let tty = CString::new(tty).map_err(|_| "a terminal name with a NUL")?;
        step("pam_set_item(PAM_TTY)", unsafe {
            (pam.set_item)(pamh, PAM_TTY, tty.as_ptr().cast())
        })?;
    }
    step("pam_acct_mgmt", unsafe { (pam.acct_mgmt)(pamh, 0) })?;
    step("pam_setcred", unsafe {
        (pam.setcred)(pamh, PAM_ESTABLISH_CRED)
    })?;
    if let Err(error) = step("pam_open_session", unsafe { (pam.open_session)(pamh, 0) }) {
        unsafe { (pam.setcred)(pamh, PAM_DELETE_CRED) };
        return Err(error);
    }
    let ran = session(&environment(pam, pamh));
    let closed = step("pam_close_session", unsafe { (pam.close_session)(pamh, 0) });
    unsafe { (pam.setcred)(pamh, PAM_DELETE_CRED) };
    let ran = ran?;
    closed.map(|()| ran)
}

/// The environment the session modules set on `pamh`, as `NAME=value`.
fn environment(pam: &Pam, pamh: PamHandle) -> Vec<String> {
    // SAFETY: pam_getenvlist answers a malloc'd, null-terminated array of malloc'd strings,
    // which the caller frees; null when it has none.
    let list = unsafe { (pam.getenvlist)(pamh) };
    let mut env = Vec::new();
    if list.is_null() {
        return env;
    }
    let mut at = list;
    loop {
        let entry = unsafe { *at };
        if entry.is_null() {
            break;
        }
        env.push(
            unsafe { CStr::from_ptr(entry) }
                .to_string_lossy()
                .into_owned(),
        );
        unsafe { libc::free(entry.cast()) };
        at = unsafe { at.add(1) };
    }
    unsafe { libc::free(list.cast()) };
    env
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bad inputs are fail-closed: never `Ok`.
    #[test]
    fn bad_library_or_password_never_authenticates() {
        // A missing library is fail-closed: never `Ok`, always `Error`.
        let out = authenticate(
            "libdefinitely-not-a-real-pam.so.999",
            "login",
            "nobody",
            "x",
        );
        assert_eq!(out, Outcome::Error);

        // A password containing an interior NUL cannot be a valid credential;
        // it is rejected as denied (bad credential), never accepted.
        // We can only reach the CString check if the library loads; if
        // libpam.so.0 is unavailable this returns Error, which is also
        // never Ok — either way the invariant "never Ok for a bad input"
        // holds.
        let out = authenticate("libpam.so.0", "login", "nobody", "a\0b");
        assert_ne!(out, Outcome::Ok);
    }

    /// Full PAM path, opt-in: authenticate a **guaranteed-unknown** user
    /// and assert PAM denies it. This drives dlopen + the conversation
    /// callback + `pam_authenticate` against the live PAM stack.
    ///
    /// An unknown user is used deliberately: a *known* local account may be
    /// passwordless (`passwd -S` reports `NP`), in which case `pam_unix`'s
    /// `nullok` legitimately returns success regardless of the typed password
    /// — that is PAM policy, not a helper fault. An unknown user has no
    /// entry to match, so any sane stack denies it, giving a stable deny
    /// oracle across environments.
    ///
    /// A failed auth trips `pam_unix`'s ~2s fail delay; the unknown user has
    /// no entry for `pam_faillock` to count against.
    #[test]
    fn real_pam_denies_unknown_user() {
        let service =
            std::env::var("TILO_UNLOCK_PAM_SERVICE").unwrap_or_else(|_| "login".to_string());
        let out = authenticate(
            "libpam.so.0",
            &service,
            "tilo-nonexistent-user-8f3a2b1c",
            "irrelevant-password",
        );
        // An unknown user must never authenticate. Depending on whether the
        // unprivileged test process may run the stack this is Denied (the
        // normal outcome) or Error (stack unavailable) — never Ok.
        assert_ne!(out, Outcome::Ok, "an unknown user must never authenticate");
    }

    /// A stack of the service `name` in a directory of its own, whose `pam_exec` steps write
    /// each step PAM ran, as whom and on which terminal, to `steps`; `account` is the account
    /// stack's line.
    fn stack(dir: &Path, name: &str, account: &str) -> std::path::PathBuf {
        use std::os::unix::fs::PermissionsExt as _;
        let steps = dir.join("steps");
        let step = dir.join("step");
        std::fs::write(
            &step,
            format!(
                "#!/bin/sh\necho \"$PAM_TYPE $PAM_USER $PAM_TTY\" >> {}\n",
                steps.display()
            ),
        )
        .unwrap();
        std::fs::set_permissions(&step, std::fs::Permissions::from_mode(0o755)).unwrap();
        let env = dir.join("env.conf");
        std::fs::write(&env, "TILO_SIGNED_IN DEFAULT=yes\n").unwrap();
        std::fs::write(
            dir.join(name),
            format!(
                "auth required pam_permit.so\n\
                 {account}\n\
                 account required pam_exec.so quiet {step}\n\
                 session required pam_exec.so quiet {step}\n\
                 session required pam_env.so readenv=0 conffile={env}\n",
                step = step.display(),
                env = env.display(),
            ),
        )
        .unwrap();
        steps
    }

    /// The sign-in runs a greeter's login: the account is checked, the session opened, the
    /// session runs with what the session modules set, and once it ended the session is closed,
    /// all on the terminal it was given.
    #[test]
    fn a_sign_in_runs_its_session_between_the_open_and_the_close() {
        let dir = tempfile::tempdir().unwrap();
        let steps = stack(dir.path(), "sign-in", "account required pam_permit.so");
        let stack = Stack {
            lib: "libpam.so.0",
            service: "sign-in",
            confdir: Some(dir.path()),
        };
        let mut seen = Vec::new();
        let status = sign_in(&stack, "tilo-test-person", Some("/dev/tty9"), |env| {
            seen = env.to_vec();
            let mut log = std::fs::OpenOptions::new()
                .append(true)
                .open(&steps)
                .unwrap();
            std::io::Write::write_all(&mut log, b"the session\n").unwrap();
            Ok(7)
        });
        assert_eq!(status, Ok(7));
        assert_eq!(
            std::fs::read_to_string(&steps).unwrap(),
            "account tilo-test-person /dev/tty9\n\
             open_session tilo-test-person /dev/tty9\n\
             the session\n\
             close_session tilo-test-person /dev/tty9\n"
        );
        assert!(
            seen.iter().any(|entry| entry == "TILO_SIGNED_IN=yes"),
            "{seen:?}"
        );
    }

    /// An account the stack refuses opens no session and runs none, and says which step refused.
    #[test]
    fn a_refused_account_starts_no_session() {
        let dir = tempfile::tempdir().unwrap();
        let steps = stack(dir.path(), "sign-in", "account requisite pam_deny.so");
        let stack = Stack {
            lib: "libpam.so.0",
            service: "sign-in",
            confdir: Some(dir.path()),
        };
        let mut ran = false;
        let answer = sign_in(&stack, "tilo-test-person", None, |_| {
            ran = true;
            Ok(())
        });
        let error = answer.unwrap_err();
        assert!(error.starts_with("pam_acct_mgmt: "), "{error}");
        assert!(!ran);
        assert!(!steps.exists(), "{:?}", std::fs::read_to_string(&steps));
    }
}
