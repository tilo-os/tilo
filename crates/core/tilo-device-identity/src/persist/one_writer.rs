//! The one process that writes as this device.
//!
//! A device has one key and one sequence for the changes it signs: every receiver refuses a
//! second change under a number the key already gave one. Two processes signing as the device
//! keep two counts and hand out the same numbers, and two endpoints under one key push each
//! other off the network. So the device's daemon takes its key with [`take_device_key`]: an
//! exclusive lock on the key file, kept until the daemon lets go of the device. A second process
//! that takes the key meanwhile is refused, and told which process has it
//! ([`PersistError::KeyInUse`]).
//!
//! Inside the daemon, every read of the key ([`super::read_device_key`] and what calls it) is
//! answered from the key it took, without opening the file again: its workspace service and the
//! rest of the daemon sign with that one key, never a copy read on the side.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use ed25519_dalek::SigningKey;
#[cfg(target_os = "linux")]
use zeroize::Zeroizing;

use super::{IdentityPaths, PersistError};

/// A key this process took, by where it is kept.
struct Taken {
    path: PathBuf,
    /// The file's device and inode, so a read through another name for the same file finds it.
    file: Option<(u64, u64)>,
    key: SigningKey,
}

/// The keys this process took, while it keeps them.
static TAKEN: Mutex<Vec<Taken>> = Mutex::new(Vec::new());

fn taken() -> std::sync::MutexGuard<'static, Vec<Taken>> {
    TAKEN
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The device and inode of the file at `path`, when it names one.
#[cfg(unix)]
fn file_at(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt as _;
    fs::metadata(path)
        .ok()
        .map(|metadata| (metadata.dev(), metadata.ino()))
}

#[cfg(not(unix))]
fn file_at(_path: &Path) -> Option<(u64, u64)> {
    None
}

impl Taken {
    /// Whether this is the key kept at `path`, whose file is `file`: by its name, or by the file
    /// itself, reached through another name. A key taken from a file answers only while that file
    /// is still where it was taken from: once it is removed, the device's key is gone and this
    /// process no longer signs as the device; once another file is put there, that file's key is
    /// the device's; and another file given the gone one's device and inode is not this key's.
    fn is_at(&self, path: &Path, file: Option<(u64, u64)>) -> bool {
        if self.path == path {
            // A key kept in the platform's store has no file to follow.
            return self.file.is_none() || self.file == file;
        }
        file.is_some() && self.file == file && file_at(&self.path) == self.file
    }
}

/// The key at `path`, when this process took it.
pub(super) fn taken_here(path: &Path) -> Option<SigningKey> {
    let taken = taken();
    if taken.is_empty() {
        return None;
    }
    let file = file_at(path);
    taken
        .iter()
        .find(|taken| taken.is_at(path, file))
        .map(|taken| taken.key.clone())
}

/// The key this process took from where `paths` keeps it ([`take_device_key`]): what the
/// daemon's own parts (its workspace service, the identity authority) sign with. It is never read
/// from the file or the platform's store again.
///
/// # Errors
/// This process did not take the key: only the device's daemon signs as the device
/// ([`PersistError::NotTheDaemon`]).
pub fn taken_device_key(paths: &IdentityPaths) -> Result<SigningKey, PersistError> {
    taken_here(&paths.device_privkey).ok_or(PersistError::NotTheDaemon)
}

/// This device's public key, from where `paths` keeps it: the key this process took, in the
/// device's daemon; otherwise the daemon's answer. Nothing here opens the key file.
///
/// # Errors
/// This process is not the daemon and the daemon is not running ([`io::ErrorKind::NotConnected`],
/// "the device service isn't running on this computer"), or it did not answer.
pub fn device_public_key(paths: &IdentityPaths) -> Result<[u8; 32], PersistError> {
    if let Some(key) = taken_here(&paths.device_privkey) {
        return Ok(key.verifying_key().to_bytes());
    }
    crate::login::daemon::DeviceActions::here(paths.clone())
        .map_err(|message| PersistError::Io(io::Error::other(message)))?
        .device_key()
        .map_err(|refusal| {
            let kind = if refusal.not_running() {
                io::ErrorKind::NotConnected
            } else {
                io::ErrorKind::Other
            };
            PersistError::Io(io::Error::new(kind, refusal))
        })
}

/// Forget the key this process took at `path`: the key there is being replaced.
pub(super) fn forget(path: &Path) {
    taken().retain(|taken| taken.path != path);
}

/// This device's key, taken by the one process that writes as the device: dropping it lets go
/// of the device's key for the next daemon.
#[must_use = "the device's key is let go of when this is dropped"]
pub struct DeviceKeyLock {
    key: SigningKey,
    path: PathBuf,
    /// The exclusive lock that makes this process the device's one writer: on the key file
    /// itself, or, for a key kept in the platform's secret store, on a per-boot lock file named
    /// for it ([`platform_store_lock`]).
    _lock: advisory_lock::FileLock,
}

impl DeviceKeyLock {
    /// The device's key.
    #[must_use]
    pub const fn key(&self) -> &SigningKey {
        &self.key
    }
}

impl Drop for DeviceKeyLock {
    fn drop(&mut self) {
        forget(&self.path);
    }
}

impl std::fmt::Debug for DeviceKeyLock {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DeviceKeyLock")
            .field("device", &hex::encode(self.key.verifying_key().to_bytes()))
            .finish_non_exhaustive()
    }
}

/// Take this device's key from where `paths` keeps it, as the one process that writes as the
/// device: its daemon. While the returned lock lives, a second process taking the key is refused,
/// and reads of the key in this process answer this one.
///
/// A key file is locked itself: `flock` on Unix, `LockFileEx` on Windows. A key kept in the
/// platform's secret store (the login Keychain on macOS, the Keystore-wrapped store on Android)
/// has no file of its own, so the lock is taken on a per-boot lock file named for the key
/// ([`lock_record_path`]), which records the process that took it. The holder of either records
/// itself there too, never beside the key, and nothing needs to write the key's directory.
///
/// # Errors
/// Another process took the key ([`PersistError::KeyInUse`]), this process took it already, or
/// it cannot be read as [`super::read_device_key`] reads it.
pub fn take_device_key(paths: &IdentityPaths) -> Result<DeviceKeyLock, PersistError> {
    let path = paths.device_privkey.clone();
    // One take at a time: two threads of this process opening the file would refuse each other.
    let mut taken = taken();
    let file = file_at(&path);
    if taken.iter().any(|taken| taken.is_at(&path, file)) {
        return Err(PersistError::KeyInUse {
            pid: Some(std::process::id()),
            program: program_of(std::process::id()),
        });
    }
    let (key, lock) = if paths.device_key_ownership == super::DeviceKeyOwnership::File {
        take_file(paths, &path)?
    } else {
        let lock = platform_store_lock(paths, &path)?;
        (super::load_device_key(paths)?, lock)
    };
    taken.push(Taken {
        path: path.clone(),
        file,
        key: key.clone(),
    });
    drop(taken);
    Ok(DeviceKeyLock {
        key,
        path,
        _lock: lock,
    })
}

/// The per-boot directory this process keeps the record of a device key's lock holder in: the one
/// `paths` names, else the unit's `$RUNTIME_DIRECTORY` (systemd's `RuntimeDirectory=`), else this
/// login's runtime directory (`$XDG_RUNTIME_DIR`, or the per-user `$TMPDIR` on macOS). Never the
/// key's own directory: that one is the device daemon's alone, and read-only to every other unit,
/// which must not need a write there to prove it holds the key.
///
/// A holder's pid only means something for this boot, so a record belongs in a directory this
/// boot owns and removes. A process started without one (a test's harness, a job) has nowhere to
/// record and is refused by the lock alone; one that runs several people's daemons, or a test,
/// names a directory with [`IdentityPaths::with_lock_records`].
fn lock_records_dir(paths: &IdentityPaths) -> Option<PathBuf> {
    if let Some(dir) = &paths.lock_records {
        return Some(dir.clone());
    }
    if let Some(unit) = std::env::var_os("RUNTIME_DIRECTORY")
        .and_then(|dirs| std::env::split_paths(&dirs).find(|dir| dir.is_absolute()))
    {
        return Some(unit.join("device-key-records"));
    }
    #[cfg(windows)]
    let runtime = Some(std::env::temp_dir());
    #[cfg(not(windows))]
    let runtime = tilo_paths::runtime_dir();
    runtime.map(|dir| dir.join("tilo").join("device-key-records"))
}

/// The file the holder of the lock on the key at `path` records itself in, and the one a process
/// the key refuses reads: named for the key, in [`lock_records_dir`], so two keys taken in one
/// process never share a record. The record is also the lock file of a key the platform's secret
/// store keeps, which has no file of its own to lock.
fn lock_record_path(paths: &IdentityPaths, path: &Path) -> Option<PathBuf> {
    lock_records_dir(paths).map(|dir| dir.join(format!("{}.lock", record_name(path))))
}

/// The name a key's record is filed under: a digest of where the key is kept, stable across
/// processes and builds, so a process refused the key knows where its holder recorded itself.
fn record_name(path: &Path) -> String {
    // FNV-1a over the path, whose bytes every platform names the same way.
    let mut digest: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in path.as_os_str().as_encoded_bytes() {
        digest ^= u64::from(*byte);
        digest = digest.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("device-key-{digest:016x}")
}

/// Record this process as the key's lock holder, so a second process is told which one took it.
/// Diagnostic, as the lock's own record is: the lock alone decides who writes as the device.
fn record_lock_owner(paths: &IdentityPaths, path: &Path) -> io::Result<()> {
    let Some(record) = lock_record_path(paths, path) else {
        // This process has no per-boot directory to record in, so there is nothing a peer could
        // read: not writing beside the key is the point.
        return Ok(());
    };
    make_record_dir(&record)?;
    write_record(&record, std::process::id().to_string().as_bytes())
}

/// Make the directory the record at `record` is kept in, and every directory above it this
/// process makes, this account's own and private (0700). It sits under the login's runtime
/// directory, where the daemon's sockets require every directory this account made there to be
/// private: an ordinary `create_dir_all` would leave `tilo` open to the group and every other
/// unit, and the daemon would refuse the account's own sockets directory.
fn make_record_dir(record: &Path) -> io::Result<()> {
    match record.parent() {
        Some(parent) => tilo_files::native::private::directory(parent).map(drop),
        None => Ok(()),
    }
}

/// Replace the record at `record` with `pid`: the record's name says where a key is kept, and a
/// peer may have made one, so the name is replaced rather than followed.
#[cfg(windows)]
fn write_record(record: &Path, pid: &[u8]) -> io::Result<()> {
    tilo_files::native::private::write_atomic(record, pid)
}

/// [`write_record`] on Unix: a temporary name and a rename, so the record is never half-written
/// and a name a peer made is replaced, never followed.
#[cfg(not(windows))]
fn write_record(record: &Path, pid: &[u8]) -> io::Result<()> {
    tilo_files::native::atomic::write_with_mode(record, pid, 0o600)
}

/// The exclusive lock on the lock file of a key kept in the platform's secret store, with this
/// process recorded in it so a second process is told which one took the key. The store has no
/// key file to lock, so its lock is this record file. Where this process has no per-boot
/// directory (an Android app has none) the store's place itself keeps it: that tree is the app's
/// own private data, not the device daemon's key directory, and the store's key is not a file
/// there to be written beside.
fn platform_store_lock(
    paths: &IdentityPaths,
    path: &Path,
) -> Result<advisory_lock::FileLock, PersistError> {
    let lock_path =
        lock_record_path(paths, path).unwrap_or_else(|| path.with_file_name("keypair.lock"));
    make_record_dir(&lock_path)?;
    match advisory_lock::FileLock::try_open(&lock_path, advisory_lock::LockMode::Exclusive) {
        Ok(lock) => {
            lock.resource_owner()?;
            Ok(lock)
        }
        Err(advisory_lock::TryLockError::WouldBlock) => {
            let pid = advisory_lock::owner_pid(&lock_path);
            Err(PersistError::KeyInUse {
                pid,
                program: pid.and_then(program_of),
            })
        }
        Err(advisory_lock::TryLockError::Error(error)) => Err(error.into()),
    }
}

#[cfg(unix)]
fn take_file(
    paths: &IdentityPaths,
    path: &Path,
) -> Result<(SigningKey, advisory_lock::FileLock), PersistError> {
    super::protect_secret_process()?;
    let file = super::open_regular_without_symlinks(path).map_err(|error| {
        PersistError::Io(io::Error::new(
            error.kind(),
            format!("cannot open secret key {}: {error}", path.display()),
        ))
    })?;
    let opened = {
        use std::os::unix::fs::MetadataExt as _;
        let metadata = file.metadata()?;
        (metadata.dev(), metadata.ino())
    };
    let lock = match advisory_lock::FileLock::try_exclusive(file) {
        Ok(lock) => lock,
        Err(advisory_lock::TryLockError::WouldBlock) => {
            // The holder records itself as it takes the key; `/proc/locks` is the fallback for a
            // holder that has no per-boot directory to record in.
            let pid = lock_record_path(paths, path)
                .and_then(|record| advisory_lock::owner_pid(&record))
                .or_else(|| lock_owner(opened));
            return Err(PersistError::KeyInUse {
                pid,
                program: pid.and_then(program_of),
            });
        }
        Err(advisory_lock::TryLockError::Error(error)) => return Err(error.into()),
    };
    record_lock_owner(paths, path)?;
    let key = super::signing_key_from_open_file(
        lock.file(),
        path,
        0o007,
        super::SecretOwner::RootOrReader,
    )?;
    // As a read of the key does: this process is non-dumpable now, and proves to the person's
    // Secret Service that it took the device's key instead.
    #[cfg(target_os = "linux")]
    tilo_secrets::arm_device_proof(Zeroizing::new(key.to_bytes()).as_ref());
    Ok((key, lock))
}

/// On Windows the key file is locked with `LockFileEx` over the whole file: a second process
/// cannot lock it, nor read the bytes the lock covers, while the daemon keeps it. The key is read
/// through the handle that took the lock. Windows does not say which process has a file locked,
/// so a holder records itself in its per-boot directory ([`lock_records_dir`]) and a refusal
/// names it from there.
#[cfg(not(unix))]
fn take_file(
    paths: &IdentityPaths,
    path: &Path,
) -> Result<(SigningKey, advisory_lock::FileLock), PersistError> {
    let file = fs::File::open(path).map_err(|error| {
        PersistError::Io(io::Error::new(
            error.kind(),
            format!("cannot open secret key {}: {error}", path.display()),
        ))
    })?;
    let lock = match advisory_lock::FileLock::try_exclusive(file) {
        Ok(lock) => lock,
        Err(advisory_lock::TryLockError::WouldBlock) => {
            let pid =
                lock_record_path(paths, path).and_then(|record| advisory_lock::owner_pid(&record));
            return Err(PersistError::KeyInUse {
                pid,
                program: pid.and_then(program_of),
            });
        }
        Err(advisory_lock::TryLockError::Error(error)) => return Err(error.into()),
    };
    record_lock_owner(paths, path)?;
    let key = super::signing_key_from_open_file(
        lock.file(),
        path,
        0o007,
        super::SecretOwner::RootOrReader,
    )?;
    Ok((key, lock))
}

/// The process whose lock on the file `(device, inode)` refuses this one, as the kernel lists
/// it: `/proc/locks` names each `flock` lock's process and file.
#[cfg(target_os = "linux")]
fn lock_owner((device, inode): (u64, u64)) -> Option<u32> {
    // The kernel's `MAJOR:MINOR:INODE`, its numbers in hex, the inode's in decimal.
    let major = ((device >> 8) & 0xfff) | ((device >> 32) & !0xfff);
    let minor = (device & 0xff) | ((device >> 12) & !0xff);
    let file = format!("{major:02x}:{minor:02x}:{inode}");
    let locks = fs::read_to_string("/proc/locks").ok()?;
    locks.lines().find_map(|line| {
        let mut fields = line.split_whitespace().skip(1);
        // A waiting lock is listed as `->` before its kind; only a granted one refuses.
        if fields.next()? != "FLOCK" {
            return None;
        }
        let _advisory = fields.next()?;
        if fields.next()? != "WRITE" {
            return None;
        }
        let pid = fields.next()?.parse::<u32>().ok()?;
        (fields.next()? == file && pid != 0).then_some(pid)
    })
}

#[cfg(all(unix, not(target_os = "linux")))]
fn lock_owner(_file: (u64, u64)) -> Option<u32> {
    None
}

/// The name of the program process `pid` runs, when this system says.
fn program_of(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        None
    }
}

/// How [`PersistError::KeyInUse`] names the process that took the key.
pub(super) fn in_use_by(pid: Option<u32>, program: Option<&str>) -> String {
    match (pid, program) {
        (Some(pid), Some(program)) => format!("{pid} ({program})"),
        (Some(pid), None) => pid.to_string(),
        (None, _) => "another process".to_owned(),
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;

    /// The child this test starts takes the key under the root this names, says so, and keeps
    /// it until its standard input ends.
    const CHILD: &str = "TILO_TEST_TAKE_DEVICE_KEY_UNDER";
    /// Set for a child that takes a key kept in the platform's secret store.
    const CHILD_STORE: &str = "TILO_TEST_TAKE_DEVICE_KEY_FROM_STORE";
    /// What the child says once it took the key.
    const SAID_TAKEN: &str = "the device key is taken";
    const FILE_TEST: &str =
        "persist::one_writer::tests::a_second_process_taking_the_key_is_refused_naming_the_first";
    const STORE_TEST: &str = "persist::one_writer::tests::a_second_process_taking_a_key_the_platform_store_keeps_is_refused_naming_the_first";
    const READ_ONLY_TEST: &str = "persist::one_writer::tests::a_read_only_key_directory_still_takes_the_lock_and_names_its_holder";

    /// A key under `root`, in a file or in the platform's secret store, which this thread's
    /// store keeps for the test. Its lock holder records itself in `root/run`, the per-boot
    /// directory this test gives it in place of a runtime directory: the key's own directory
    /// stays as the daemon left it.
    fn device_key_under(root: &Path, store: bool) -> IdentityPaths {
        let paths = IdentityPaths::under(root);
        let paths = if store {
            paths.with_device_key_ownership(super::super::DeviceKeyOwnership::PlatformStore)
        } else {
            paths
        }
        .with_lock_records(root.join("run"));
        super::super::load_or_create_device_key(&paths).unwrap();
        paths
    }

    /// The child's side: take the key, say so, keep it until standard input ends.
    fn take_in_child(root: &Path) {
        let store = std::env::var_os(CHILD_STORE).is_some();
        let _memory = store.then(|| tilo_secrets::scope_thread(tilo_secrets::memory_backend()));
        let paths = device_key_under(root, store);
        let lock = take_device_key(&paths).expect("the first process takes the key");
        assert_eq!(
            super::super::load_device_key(&paths).unwrap().to_bytes(),
            lock.key().to_bytes(),
            "a read in the process that took the key answers that key"
        );
        println!("{SAID_TAKEN}");
        let mut rest = String::new();
        let _ = io::Read::read_to_string(&mut io::stdin(), &mut rest);
        drop(lock);
    }

    /// One process writes as the device: a second one that takes its key, kept where `store`
    /// says, is refused and told which process has it, and takes it once that process let go.
    fn second_process_is_refused(test: &str, store: bool) {
        use std::io::{BufRead as _, BufReader};
        use std::process::{Command, Stdio};
        use tilo_test_env::SpawnUnderEnvLock as _;

        let _memory = store.then(|| tilo_secrets::scope_thread(tilo_secrets::memory_backend()));
        let root = tempfile::tempdir().unwrap();
        let paths = device_key_under(root.path(), store);
        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", test, "--nocapture", "--test-threads=1"])
            .env(CHILD, root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if store {
            child.env(CHILD_STORE, "1");
        }
        let mut child = child.spawn_locked().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(
            // The test harness names the test on the line the child's word ends.
            lines.any(|line| line.is_ok_and(|line| line.trim_end().ends_with(SAID_TAKEN))),
            "the first process took the key"
        );

        let refused = take_device_key(&paths).expect_err("a second process is refused");
        assert!(
            matches!(refused, PersistError::KeyInUse { pid: Some(pid), .. } if pid == child.id()),
            "{refused:?}"
        );
        let said = refused.to_string();
        assert!(
            said.starts_with(&format!(
                "this device's key is already in use by {}",
                child.id()
            )),
            "{said}"
        );

        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
        let lock = take_device_key(&paths).expect("the key is taken once the first let go");
        assert!(
            matches!(take_device_key(&paths), Err(PersistError::KeyInUse { pid: Some(pid), .. }) if pid == std::process::id()),
            "this process takes the key once"
        );
        drop(lock);
        drop(take_device_key(&paths).expect("a key let go of is taken again"));
    }

    /// The names in the key's own directory, sorted: the key, and whatever else a holder wrote
    /// there.
    fn key_directory_entries(paths: &IdentityPaths) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(paths.device_privkey.parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// A key's own directory is the daemon's alone and read-only to every other unit: a holder
    /// records itself in its per-boot directory, so taking the key writes nothing beside it, and
    /// a process given only read access to the key is refused by name when the holder has it.
    fn read_only_key_directory() {
        use std::io::{BufRead as _, BufReader};
        use std::os::unix::fs::PermissionsExt as _;
        use std::process::{Command, Stdio};
        use tilo_test_env::SpawnUnderEnvLock as _;

        let root = tempfile::tempdir().unwrap();
        let paths = device_key_under(root.path(), false);
        let key_dir = paths.device_privkey.parent().unwrap().to_path_buf();
        // Read and enter, never write: what every unit but the daemon has.
        fs::set_permissions(&key_dir, fs::Permissions::from_mode(0o500)).unwrap();

        let mut child = Command::new(std::env::current_exe().unwrap());
        child
            .args(["--exact", READ_ONLY_TEST, "--nocapture", "--test-threads=1"])
            .env(CHILD, root.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut child = child.spawn_locked().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        assert!(
            lines.any(|line| line.is_ok_and(|line| line.trim_end().ends_with(SAID_TAKEN))),
            "the first process took the key with no write access to its directory"
        );

        let refused = take_device_key(&paths).expect_err("a second process is refused");
        assert!(
            matches!(refused, PersistError::KeyInUse { pid: Some(pid), .. } if pid == child.id()),
            "{refused:?}"
        );

        fs::set_permissions(&key_dir, fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(
            key_directory_entries(&paths),
            vec!["keypair.bin".to_owned()],
            "the holder wrote nothing beside the key"
        );
        assert!(
            lock_records_dir(&paths)
                .unwrap()
                .read_dir()
                .unwrap()
                .any(|entry| entry
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .starts_with("device-key-")),
            "the holder recorded itself in its per-boot directory"
        );

        drop(child.stdin.take());
        assert!(child.wait().unwrap().success());
    }

    /// The seed the key file at `path` keeps, as the file itself says.
    fn seed_in(path: &Path) -> [u8; 32] {
        <[u8; 32]>::try_from(fs::read(path).unwrap().as_slice()).unwrap()
    }

    /// One process that takes two people's device keys (a test's host running several people's
    /// daemons) answers each read with the key kept where it reads, never the other's.
    #[test]
    fn two_peoples_keys_taken_in_one_process_each_answer_their_own() {
        let (ada, bea) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (ada, bea) = (
            device_key_under(ada.path(), false),
            device_key_under(bea.path(), false),
        );
        let ada_key = take_device_key(&ada).expect("Ada's key is taken");
        let bea_key = take_device_key(&bea).expect("Bea's key is taken");
        assert_ne!(ada_key.key().to_bytes(), bea_key.key().to_bytes());
        for (paths, lock) in [(&ada, &ada_key), (&bea, &bea_key)] {
            assert_eq!(
                super::super::read_device_key(&paths.device_privkey)
                    .unwrap()
                    .to_bytes(),
                lock.key().to_bytes()
            );
            assert_eq!(
                taken_device_key(paths).unwrap().to_bytes(),
                lock.key().to_bytes()
            );
        }
        // Once Ada's key is let go of, it is read from its file again, and Bea's is still hers.
        let ada_file = seed_in(&ada.device_privkey);
        drop(ada_key);
        assert!(
            taken_device_key(&ada).is_err(),
            "Ada's key is no longer taken"
        );
        assert_eq!(
            super::super::read_device_key(&ada.device_privkey)
                .unwrap()
                .to_bytes(),
            ada_file
        );
        assert_eq!(
            taken_device_key(&bea).unwrap().to_bytes(),
            bea_key.key().to_bytes()
        );
    }

    /// A key taken from a file that is gone is never another file's: a file made later can be
    /// given the gone one's device and inode, and a read of it answers its own key.
    #[test]
    fn a_key_whose_file_is_gone_is_never_the_key_of_a_file_given_its_inode() {
        let (gone, made) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let made = device_key_under(made.path(), false);
        let made_key = seed_in(&made.device_privkey);
        let gone_path = gone.path().join("device-private").join("keypair.bin");
        let other = SigningKey::from_bytes(&[42; 32]);
        // What a process keeps of a key it took from a file since removed, whose device and
        // inode the file made later was given.
        taken().push(Taken {
            path: gone_path.clone(),
            file: file_at(&made.device_privkey),
            key: other,
        });
        let read = super::super::read_device_key(&made.device_privkey).map(|key| key.to_bytes());
        let answered_here = taken_here(&made.device_privkey).map(|key| key.to_bytes());
        forget(&gone_path);
        assert_eq!(
            answered_here, None,
            "the gone file's key answers no other file"
        );
        assert_eq!(
            read.unwrap(),
            made_key,
            "the file made later answers its own key"
        );
        // The same file reached through another name is still the key taken from it.
        let lock = take_device_key(&made).expect("the key is taken");
        let alias = gone.path().join("alias.bin");
        std::fs::hard_link(&made.device_privkey, &alias).unwrap();
        assert_eq!(
            taken_here(&alias).map(|key| key.to_bytes()),
            Some(lock.key().to_bytes()),
            "another name for the taken file answers the key taken from it"
        );
    }

    /// A device key removed from under the process that took it is gone: that process no longer
    /// signs as the device with the copy it kept, and a key put there later is answered as itself.
    #[cfg(unix)]
    #[test]
    fn a_taken_key_whose_file_is_removed_signs_nothing_more() {
        let root = tempfile::tempdir().unwrap();
        let paths = device_key_under(root.path(), false);
        let lock = take_device_key(&paths).expect("the key is taken");
        assert_eq!(
            taken_device_key(&paths).unwrap().to_bytes(),
            lock.key().to_bytes()
        );
        fs::remove_file(&paths.device_privkey).unwrap();
        assert!(
            matches!(taken_device_key(&paths), Err(PersistError::NotTheDaemon)),
            "a removed key is not the device's any more"
        );
        let other = SigningKey::from_bytes(&[7; 32]);
        fs::write(&paths.device_privkey, other.to_bytes()).unwrap();
        assert!(
            taken_device_key(&paths).is_err(),
            "the removed key never answers for a key put in its place, which was not taken"
        );
    }

    /// The login's runtime directory is where the daemon keeps its sockets, private to this
    /// account: a record made below `tilo` there must leave every directory it made private, or
    /// the daemon refuses its own sockets directory and never starts.
    #[test]
    fn recording_the_lock_owner_leaves_the_runtimes_tilo_private_for_the_daemon() {
        use std::os::unix::fs::PermissionsExt as _;
        let runtime = tempfile::tempdir().unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("XDG_RUNTIME_DIR", runtime.path())
            .remove("RUNTIME_DIRECTORY");
        let root = tempfile::tempdir().unwrap();
        let paths = device_key_under(root.path(), false)
            .with_lock_records(runtime.path().join("tilo").join("device-key-records"));
        let taken = take_device_key(&paths).expect("the key is taken");
        let tilo = runtime.path().join("tilo");
        let mode = fs::metadata(&tilo).unwrap().permissions().mode() & 0o777;
        assert_eq!(
            mode, 0o700,
            "the record's directory is this account's own private directory"
        );
        // The check the daemon makes as it starts: the sockets directory below the account's
        // own runtime tree must be private.
        crate::login::daemon::profile_sockets(&paths.device_dir, Path::new("/profile/state"))
            .expect("the daemon's sockets directory is private after a take");
        drop(taken);
    }

    /// A key the platform's secret store keeps has no key file to lock, and an app with no
    /// runtime directory of its own (Android) still keeps its tree: the lock is one writer's
    /// there, and a process that took it is named.
    #[test]
    fn a_store_key_with_no_runtime_directory_is_locked_at_its_own_place() {
        let mut env = tilo_test_env::ScopedEnv::new();
        env.remove("XDG_RUNTIME_DIR").remove("RUNTIME_DIRECTORY");
        let _memory = tilo_secrets::scope_thread(tilo_secrets::memory_backend());
        let root = tempfile::tempdir().unwrap();
        let paths = IdentityPaths::under(root.path())
            .with_device_key_ownership(super::super::DeviceKeyOwnership::PlatformStore);
        super::super::load_or_create_device_key(&paths).unwrap();
        assert!(
            lock_records_dir(&paths).is_none(),
            "this process has no per-boot directory to record in"
        );
        let taken = take_device_key(&paths).expect("the store's key is taken");
        assert!(
            matches!(take_device_key(&paths), Err(PersistError::KeyInUse { pid: Some(pid), .. }) if pid == std::process::id()),
            "this process takes the store's key once"
        );
        drop(taken);
        drop(take_device_key(&paths).expect("a key let go of is taken again"));
        assert!(
            paths
                .device_privkey
                .with_file_name("keypair.lock")
                .is_file(),
            "the store's own tree keeps the lock"
        );
    }

    #[test]
    fn a_second_process_taking_the_key_is_refused_naming_the_first() {
        if let Some(root) = std::env::var_os(CHILD) {
            take_in_child(Path::new(&root));
            return;
        }
        second_process_is_refused(FILE_TEST, false);
    }

    /// The daemon's key directory is read-only to every other unit: a holder's record lives in
    /// its per-boot directory, so the lock is taken without writing beside the key.
    #[test]
    fn a_read_only_key_directory_still_takes_the_lock_and_names_its_holder() {
        if let Some(root) = std::env::var_os(CHILD) {
            take_in_child(Path::new(&root));
            return;
        }
        read_only_key_directory();
    }

    /// The login Keychain and the Android Keystore have no file to lock: the lock beside the
    /// key's place refuses a second process all the same.
    #[test]
    fn a_second_process_taking_a_key_the_platform_store_keeps_is_refused_naming_the_first() {
        if let Some(root) = std::env::var_os(CHILD) {
            take_in_child(Path::new(&root));
            return;
        }
        second_process_is_refused(STORE_TEST, true);
    }
}
