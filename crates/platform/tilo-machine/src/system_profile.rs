//! Which daemon is the computer's own: the one that serves the computer's profile as the account
//! that owns it, root or the device daemon's account.
//!
//! The computer's daemon is the one root-only actions trust (issuing a device's ticket, acting for
//! the person whose root this device holds), so its path alone never says so: a user namespace, a
//! container, a bind mount, or a host with no such directory under a writable parent each let any
//! account name or make it. What says so is who owns the directory, read from the directory itself
//! and never through a link, and that the daemon runs as that same account.

use std::path::{Path, PathBuf};

/// The account the device's daemon runs as wherever the computer runs it as the system's (Tilo
/// OS's unit says `User=tilo`), the one process besides root that reads the machine's key.
pub const DAEMON_ACCOUNT: &str = "tilo";

/// The computer's profile and the accounts that may serve it: the one rule every client that looks
/// for the computer's daemon and every daemon that judges itself read.
#[derive(Clone, Debug)]
pub struct SystemProfile {
    /// Where the computer's profile is: [`crate::DAEMON_SYSTEM_PROFILE`].
    path: PathBuf,
    /// The uid of [`DAEMON_ACCOUNT`], on a computer that has it.
    daemon_account: Option<u32>,
    /// The account this process runs as: its effective uid.
    running_as: u32,
}

impl SystemProfile {
    /// This computer's: [`crate::DAEMON_SYSTEM_PROFILE`], its [`DAEMON_ACCOUNT`], and this
    /// process's effective uid.
    #[must_use]
    pub fn here() -> Self {
        #[cfg(unix)]
        let (daemon_account, running_as) = {
            static DAEMON_ACCOUNT_UID: std::sync::OnceLock<Option<u32>> =
                std::sync::OnceLock::new();
            (
                *DAEMON_ACCOUNT_UID.get_or_init(|| daemon_account().ok().map(|(uid, _)| uid)),
                rustix::process::geteuid().as_raw(),
            )
        };
        #[cfg(not(unix))]
        let (daemon_account, running_as) = (None, u32::MAX);
        Self::new(
            PathBuf::from(crate::DAEMON_SYSTEM_PROFILE),
            daemon_account,
            running_as,
        )
    }

    /// The computer's profile at `path`, the device daemon's account `daemon_account`, judged by a
    /// process running as `running_as`.
    #[must_use]
    pub fn new(path: PathBuf, daemon_account: Option<u32>, running_as: u32) -> Self {
        Self {
            path,
            daemon_account,
            running_as,
        }
    }

    /// Whether `uid` may own the computer's profile: root, or the device daemon's account.
    fn may_own(&self, uid: u32) -> bool {
        uid == 0 || self.daemon_account == Some(uid)
    }

    /// Whether the daemon serving the profile `named` (the unit's own when none is named, on a
    /// computer whose daemon is the system's: `system`) is the computer's, as a client looking for
    /// it judges: the profile is the computer's, and root or the device daemon's account owns it.
    /// Any other profile is served apart, as one account's (a test's, a VM host's, a stack's).
    #[must_use]
    pub fn reached(&self, system: bool, named: Option<&Path>) -> bool {
        let profile = match named {
            Some(profile) => profile,
            None if system => &self.path,
            None => return false,
        };
        profile == self.path && owner_unfollowed(profile).is_some_and(|uid| self.may_own(uid))
    }

    /// Whether a daemon serving `profile` as this process is the computer's: `profile` is the
    /// computer's, this process runs as root or the device daemon's account, and that same account
    /// owns the directory, read from the directory opened without following a link. Any other
    /// profile is one account's.
    ///
    /// # Errors
    /// `profile` is the computer's and this process may not serve it: the directory is missing, a
    /// link or not a directory, or it is owned by another account than this process's, or by one
    /// other than root and the device daemon's. Such a daemon never serves it as one account's.
    pub fn serves(&self, profile: &Path) -> Result<bool, String> {
        if profile != self.path {
            return Ok(false);
        }
        let shown = profile.display();
        let owner = owner_opened(profile).map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => format!(
                "the computer's profile {shown} does not exist: the system makes it, owned by \
                 {DAEMON_ACCOUNT}, and no daemon makes it itself"
            ),
            _ => format!("the computer's profile {shown} cannot be opened as a directory: {error}"),
        })?;
        if !self.may_own(owner) {
            return Err(format!(
                "{shown} is owned by {}, not by root or {DAEMON_ACCOUNT}: no daemon serves it as \
                 the computer's",
                account_shown(owner)
            ));
        }
        if owner != self.running_as {
            return Err(format!(
                "{shown} is owned by {}, and this daemon runs as {}: only the account that owns \
                 the computer's profile serves it",
                account_shown(owner),
                account_shown(self.running_as)
            ));
        }
        Ok(true)
    }
}

/// The owner of the directory at `path`, read without following a link: `None` where it is
/// missing, a link, or not a directory. A client reads it by name, as it may not open a profile
/// private to the daemon.
#[cfg(unix)]
fn owner_unfollowed(path: &Path) -> Option<u32> {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::symlink_metadata(path)
        .ok()
        .filter(std::fs::Metadata::is_dir)
        .map(|metadata| metadata.uid())
}

#[cfg(not(unix))]
fn owner_unfollowed(_path: &Path) -> Option<u32> {
    None
}

/// The owner of the directory at `path`, opened without following a link and read from what was
/// opened, so nothing swapped in after the check is what was judged.
#[cfg(unix)]
fn owner_opened(path: &Path) -> std::io::Result<u32> {
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    let opened = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC)
        .open(path)?;
    Ok(opened.metadata()?.uid())
}

#[cfg(not(unix))]
fn owner_opened(_path: &Path) -> std::io::Result<u32> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// `uid N (name)`, or `uid N` for an account this computer names no one.
#[must_use]
pub fn account_shown(uid: u32) -> String {
    match account_name(uid) {
        Some(name) => format!("uid {uid} ({name})"),
        None => format!("uid {uid}"),
    }
}

/// The uid and primary gid of [`DAEMON_ACCOUNT`].
///
/// # Errors
/// This computer has no such account.
#[cfg(unix)]
pub fn daemon_account() -> std::io::Result<(u32, u32)> {
    let name = std::ffi::CString::new(DAEMON_ACCOUNT).map_err(std::io::Error::other)?;
    // SAFETY: an all-zero passwd is a valid out-buffer for getpwnam_r.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: a NUL-terminated name, and out-pointers to the entry, its string buffer of the
    // length given, and the result, all live for the call.
    let rc = unsafe {
        libc::getpwnam_r(
            name.as_ptr(),
            &raw mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut found,
        )
    };
    if rc != 0 || found.is_null() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("this computer has no `{DAEMON_ACCOUNT}` account for its device daemon"),
        ));
    }
    Ok((entry.pw_uid, entry.pw_gid))
}

/// The name of the account `uid`, when this computer names one.
#[cfg(unix)]
fn account_name(uid: u32) -> Option<String> {
    // SAFETY: an all-zero passwd is a valid out-buffer for getpwuid_r.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut buffer = vec![0_u8; 16 * 1024];
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: out-pointers to the entry, its string buffer of the length given, and the result,
    // all live for the call.
    let rc = unsafe {
        libc::getpwuid_r(
            uid,
            &raw mut entry,
            buffer.as_mut_ptr().cast(),
            buffer.len(),
            &raw mut found,
        )
    };
    if rc != 0 || found.is_null() || entry.pw_name.is_null() {
        return None;
    }
    // SAFETY: getpwuid_r succeeded, so `pw_name` points at a NUL-terminated name in `buffer`.
    let name = unsafe { std::ffi::CStr::from_ptr(entry.pw_name) };
    Some(name.to_string_lossy().into_owned())
}

#[cfg(not(unix))]
fn account_name(_uid: u32) -> Option<String> {
    None
}
