//! The system store's publisher lists, and changing every setting of the device and the person's
//! system settings (`settings.system`): what only the Settings the system ships may do.
//!
//! A package asks for it in its signed manifest's `[capabilities]`, and holds it only when the
//! system store lists the key that signed it among the system's app publishers
//! ([`SYSTEM_APP_PUBLISHERS_FILE`]). Any other package that asks for it is refused at install, so a
//! third-party app never holds it, whatever trust the person gives its publisher: a self-signed
//! development build included.
//!
//! A list is trusted for where it is only when the store's own account wrote it. A live device's
//! list is root's alone, and in a development build the account running its daemon may own it
//! too (the same build profile that lets that daemon be pointed at the list it reads). An offline
//! build's list is root's or the account that builds it. The store directory and the file must
//! belong to that account, the file is opened without following a link, and no one else may write
//! it. Only the image build, the host package and a development state's setup write one, before
//! the daemon starts; nothing adds to it while the device runs.
//!
//! Only the process that keeps the device's stores reads the app publishers
//! ([`keep_the_device_stores`]): the device daemon, which installs and founds workspaces, or a
//! setup writing a store before any daemon starts (`app --offline-store`). A session, an app or
//! another command refuses to, so the account the list may be owned by is always the store
//! keeper's own.
//!
//! A development build of this software (the build profile [`crate::dev_env::DEV_ENV_OVERRIDES`]
//! says so, which no app can change and no release build is) is a development state: its daemon
//! lists its own device key beside the file's keys as it reads them ([`list_dev_device`]), so a
//! development build of a system app, which that key signs, holds the system app's capability on
//! the device that built it. In any other state the list is exactly the file.

use std::path::Path;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

use tilo_lock::MutexRecover as _;

use crate::StoreError;
use crate::catalog::SystemStore;

/// File, beside the system store's registry, naming the publishers whose images this
/// installation trusts, one hex Ed25519 key per line. The OS image and the host package write the
/// publisher of the runtime they ship.
pub const SYSTEM_IMAGE_PUBLISHERS_FILE: &str = "image-publishers";

/// File, beside the system store's registry, naming the publishers of the apps the system ships,
/// in the same form: the keys a system app's capability ([`SETTINGS_SYSTEM`]) is held under. The
/// image build writes the key it signs the apps with; a list, so a key can be rotated.
pub const SYSTEM_APP_PUBLISHERS_FILE: &str = "system-app-publishers";

/// The capability: changing every setting, as the settings app the system ships.
pub const SETTINGS_SYSTEM: &str = "settings.system";

/// Whether this process keeps the device's stores ([`keep_the_device_stores`]).
static KEEPS_THE_DEVICE_STORES: AtomicBool = AtomicBool::new(false);

/// Whether this process writes an offline store it is building ([`offline_build`]): the one
/// case where the account that runs it may own the publishers list it reads, because the store
/// is that account's own build output.
static OFFLINE_BUILD: AtomicBool = AtomicBool::new(false);

/// Say this process keeps the device's stores, and so alone reads their app publishers: the
/// device daemon, at its start, and a setup writing a store before any daemon starts
/// (`app --offline-store`). Never undone.
pub fn keep_the_device_stores() {
    KEEPS_THE_DEVICE_STORES.store(true, Ordering::Release);
}

/// Say this process writes an offline store it is building (`app --offline-store`), before it
/// installs into it: the store's own account may own the publishers list it reads. Never said by
/// a daemon installing for a device.
///
/// The install-time gate this serves is advisory for such a store: whoever builds it chooses its
/// list. The real boundary is the founding-time re-read of the image list
/// (`tilo-workspace-service`'s `installed_apps`), which decides what a workspace runs.
pub fn offline_build() {
    OFFLINE_BUILD.store(true, Ordering::Release);
}

/// Whether this process writes an offline store it is building ([`offline_build`]).
#[must_use]
pub fn is_offline_build() -> bool {
    OFFLINE_BUILD.load(Ordering::Acquire)
}

/// The device key a development state's daemon lists beside the file's keys
/// ([`list_dev_device`]).
static DEV_DEVICE: Mutex<Option<[u8; 32]>> = Mutex::new(None);

/// List `device`, this daemon's own device key, among the system's app publishers it reads, when
/// this is a development build ([`crate::dev_env::DEV_ENV_OVERRIDES`]): what lets the development
/// builds it signs of a system app hold that app's capability here. Whether it listed it: never
/// in a release build.
pub fn list_dev_device(device: [u8; 32]) -> bool {
    listed_dev_device(crate::dev_env::DEV_ENV_OVERRIDES, device)
}

/// [`list_dev_device`] as a function of the build profile, so a release build's answer is
/// assertable from a development one.
fn listed_dev_device(development: bool, device: [u8; 32]) -> bool {
    if development {
        *DEV_DEVICE.lock_recover() = Some(device);
    }
    development
}

/// The device key this development state's daemon listed ([`list_dev_device`]), if it did.
#[must_use]
pub fn dev_device() -> Option<[u8; 32]> {
    *DEV_DEVICE.lock_recover()
}

/// `keys`, with this development state's device key ([`dev_device`]) beside them.
fn with_dev_device(keys: Vec<[u8; 32]>) -> Vec<[u8; 32]> {
    with_device(keys, dev_device())
}

/// `keys`, with `device` beside them when there is one.
fn with_device(mut keys: Vec<[u8; 32]>, device: Option<[u8; 32]>) -> Vec<[u8; 32]> {
    if let Some(device) = device
        && !keys.contains(&device)
    {
        keys.push(device);
    }
    keys
}

/// Whether `manifest` asks for [`SETTINGS_SYSTEM`], required or optional.
#[must_use]
pub fn declares(manifest: &tilo_app_package::Manifest) -> bool {
    let capabilities = &manifest.capabilities;
    capabilities
        .required
        .iter()
        .chain(&capabilities.optional)
        .any(|capability| capability == SETTINGS_SYSTEM)
}

/// The image publishers the system store at `data_dir` lists ([`SYSTEM_IMAGE_PUBLISHERS_FILE`]),
/// judged as its store's own like the app publishers. The environments' tools read it as well as
/// the daemon, so any process may.
///
/// # Errors
/// As [`read_owned`], whoever reads it.
pub fn image_publishers_in(data_dir: &Path) -> Result<Vec<[u8; 32]>, StoreError> {
    read_kept(data_dir, SYSTEM_IMAGE_PUBLISHERS_FILE, true)
}

/// The app publishers the system store at `data_dir` lists ([`SYSTEM_APP_PUBLISHERS_FILE`]), and
/// in a development state its daemon's device key ([`list_dev_device`]).
///
/// # Errors
/// As [`read_owned`].
pub fn app_publishers_in(data_dir: &Path) -> Result<Vec<[u8; 32]>, StoreError> {
    read_owned(data_dir, SYSTEM_APP_PUBLISHERS_FILE).map(with_dev_device)
}

/// Publishers pinned by the image for release apps, excluding the implicit
/// development signer. A locally built package still needs a network decision.
///
/// # Errors
/// As [`read_owned`].
pub fn release_app_publishers() -> Result<Vec<[u8; 32]>, StoreError> {
    SystemStore::from_env().map_or_else(
        || Ok(Vec::new()),
        |system| read_owned(&system.data_dir, SYSTEM_APP_PUBLISHERS_FILE),
    )
}

/// The app publishers this device's system store lists, and in a development state its daemon's
/// device key: none when it has neither.
///
/// # Errors
/// As [`read_owned`].
pub fn system_app_publishers() -> Result<Vec<[u8; 32]>, StoreError> {
    release_app_publishers().map(with_dev_device)
}

/// Whether the package whose signed manifest is `manifest`, signed by `publisher`, changes every
/// setting: it asks for [`SETTINGS_SYSTEM`] and `publishers`, the system's app publishers, list its
/// key. `false` for a package that does not ask.
///
/// # Errors
/// The package asks for it and is signed by a key the system does not list: the refusal, in the
/// words a person reads.
pub fn changes_every_setting(
    manifest: &tilo_app_package::Manifest,
    publisher: &[u8; 32],
    publishers: &[[u8; 32]],
) -> Result<bool, String> {
    if !declares(manifest) {
        return Ok(false);
    }
    if publishers.contains(publisher) {
        return Ok(true);
    }
    Err(format!(
        "{} asks to change every setting, which only the Settings this system ships may do, and \
         it is signed by ed25519:{}, which this system does not list as its own publisher",
        manifest.package.id,
        hex::encode(publisher)
    ))
}

/// The keys the list `name` in the store directory `data_dir` names, trusted only as its store's
/// own ([`judged`]). A missing list names none.
///
/// # Errors
/// The list or its directory is not the store's own, is a link, or may be written by another
/// account; it is unreadable; or a line is no key.
pub(crate) fn read_owned(data_dir: &Path, name: &str) -> Result<Vec<[u8; 32]>, StoreError> {
    read_kept(
        data_dir,
        name,
        KEEPS_THE_DEVICE_STORES.load(Ordering::Acquire),
    )
}

/// [`read_owned`], refused unless `keeps`: this process keeps the device's stores.
fn read_kept(data_dir: &Path, name: &str, keeps: bool) -> Result<Vec<[u8; 32]>, StoreError> {
    let path = data_dir.join(name);
    if !keeps {
        return Err(StoreError::Refused(format!(
            "{} is read only by the device daemon, which keeps the system store, and this process \
             is not it",
            path.display()
        )));
    }
    let Some(text) = judged(data_dir, &path)? else {
        return Ok(Vec::new());
    };
    let mut keys = Vec::new();
    for line in text.lines() {
        let line = line.split('#').next().unwrap_or_default().trim();
        if line.is_empty() {
            continue;
        }
        let mut key = [0u8; 32];
        hex::decode_to_slice(line, &mut key).map_err(|_| {
            StoreError::Refused(format!(
                "{}: {line:?} is not a 64-character hex Ed25519 key",
                path.display()
            ))
        })?;
        keys.push(key);
    }
    Ok(keys)
}

/// What the list at `path` in `data_dir` says, read from the file opened without following a
/// link, when both are owned by one account that may own a system store and no other account may
/// write the list. `None` when there is no list.
#[cfg(unix)]
fn judged(data_dir: &Path, path: &Path) -> Result<Option<String>, StoreError> {
    judged_as(data_dir, path, may_own)
}

/// [`judged`], with `may_own` saying which accounts may own a system store's lists.
#[cfg(unix)]
fn judged_as(
    data_dir: &Path,
    path: &Path,
    may_own: impl Fn(u32) -> bool,
) -> Result<Option<String>, StoreError> {
    use std::io::Read as _;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};
    let refused = |why: String| StoreError::Refused(why);
    let open = |at: &Path, flags: i32| {
        std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(flags | libc::O_NOFOLLOW | libc::O_CLOEXEC)
            .open(at)
    };
    let mut file = match open(path, 0) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => {
            return Err(refused(format!(
                "{} is not a file the system store keeps: {error}",
                path.display()
            )));
        }
    };
    let directory = open(data_dir, libc::O_DIRECTORY)
        .and_then(|opened| opened.metadata())
        .map_err(|error| refused(format!("{}: {error}", data_dir.display())))?;
    let metadata = file.metadata()?;
    let owner = metadata.uid();
    let shown = tilo_machine::account_shown;
    if !metadata.is_file() {
        return Err(refused(format!("{} is not a file", path.display())));
    }
    if !may_own(owner) {
        return Err(refused(format!(
            "{} is owned by {}: a live device's system publishers list belongs to root (a \
             development build also accepts its own daemon's account), and an offline build's to \
             its builder",
            path.display(),
            shown(owner)
        )));
    }
    if owner != directory.uid() {
        return Err(refused(format!(
            "{} is owned by {}, and its store {} by {}: a publishers list is its store's own",
            path.display(),
            shown(owner),
            data_dir.display(),
            shown(directory.uid())
        )));
    }
    if metadata.mode() & 0o022 != 0 {
        return Err(refused(format!(
            "{} (owned by {}) may be written by accounts other than its owner",
            path.display(),
            shown(owner)
        )));
    }
    let mut text = String::new();
    file.read_to_string(&mut text)?;
    Ok(Some(text))
}

/// No platform but Unix keeps a system store whose owner can be judged: its lists name no one.
#[cfg(not(unix))]
fn judged(_data_dir: &Path, _path: &Path) -> Result<Option<String>, StoreError> {
    Ok(None)
}

/// Whether an account may own a system store's publishers: a live device's list is root's, and in
/// a development build the account running its daemon may own it too. An offline build
/// ([`offline_build`]) also accepts the account that builds it, whose own output the store is.
#[cfg(unix)]
fn may_own_from(offline: bool, development: bool, running_as: u32, owner: u32) -> bool {
    owner == 0
        || if offline {
            owner == running_as
        } else {
            // A development build's daemon may read a list its own account wrote: the same
            // build profile already lets its environment choose which list it reads.
            development && owner == running_as
        }
}

/// [`may_own_from`] for this process and this device.
#[cfg(unix)]
fn may_own(uid: u32) -> bool {
    may_own_from(
        OFFLINE_BUILD.load(Ordering::Acquire),
        crate::dev_env::DEV_ENV_OVERRIDES,
        rustix::process::geteuid().as_raw(),
        uid,
    )
}

#[cfg(all(test, unix))]
#[allow(
    clippy::expect_used,
    reason = "test fixtures: a failed step is the assertion"
)]
mod tests {
    use std::os::unix::fs::PermissionsExt as _;

    use super::*;

    /// A store directory holding the list `name` saying `text`, owned by this test's account,
    /// read as an offline build reads its own store: this test process keeps the devices' stores
    /// and writes them as the account it runs as.
    fn store_with(name: &str, text: &str) -> tempfile::TempDir {
        keep_the_device_stores();
        offline_build();
        let dir = tempfile::tempdir().expect("a store directory");
        std::fs::write(dir.path().join(name), text).expect("the list");
        dir
    }

    #[test]
    fn a_list_the_store_owns_names_its_keys() {
        let store = store_with(
            SYSTEM_APP_PUBLISHERS_FILE,
            &format!("{}\n", "ab".repeat(32)),
        );
        assert_eq!(
            app_publishers_in(store.path()).expect("the store's own list reads"),
            [[0xab; 32]]
        );
        let empty = tempfile::tempdir().expect("a store directory");
        assert_eq!(
            app_publishers_in(empty.path()).expect("a missing list reads"),
            Vec::<[u8; 32]>::new()
        );
    }

    /// A development build of a system app, signed by its device's own key, asks for the system
    /// app's capability: a release build never lists that key, so it is refused there; a
    /// development state lists it beside the file's keys, and it holds the capability; a build
    /// another key signed holds nothing either way.
    #[test]
    fn only_a_development_state_lists_the_device() {
        let device = ed25519_dalek::SigningKey::from_bytes(&[3; 32]);
        let other = ed25519_dalek::SigningKey::from_bytes(&[4; 32]);
        let image = [0x11; 32];
        let manifest = tilo_app_package::Manifest::from_toml_str(
            r#"
[package]
id = "so.tilo.settings"
version = "0.1.0"
kind = "app"

[publisher]
identity = "ed25519:0303030303030303030303030303030303030303030303030303030303030303"
signature = ""

[sandbox]
namespaces = ["user", "pid", "uts", "ipc", "mount", "net"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[capabilities]
optional = ["settings.system"]

[entrypoint]
bin = "bin/app"
"#,
        )
        .expect("the manifest reads");
        let signed_by = |key: &ed25519_dalek::SigningKey| key.verifying_key().to_bytes();
        assert!(
            !listed_dev_device(false, signed_by(&device)),
            "a release build lists no device"
        );
        let release = with_device(vec![image], None);
        let said = changes_every_setting(&manifest, &signed_by(&device), &release)
            .expect_err("a release build refuses the device's own build");
        assert!(said.contains("asks to change every setting"), "{said}");
        let development = with_device(vec![image], Some(signed_by(&device)));
        assert_eq!(development, [image, signed_by(&device)]);
        assert_eq!(
            changes_every_setting(&manifest, &signed_by(&device), &development),
            Ok(true),
            "a development state's own build holds it"
        );
        assert!(
            changes_every_setting(&manifest, &signed_by(&other), &development).is_err(),
            "a build another key signed holds nothing"
        );
    }

    /// A session, an app or another command keeps no store: it reads no list, its own account's
    /// included, and the refusal names the list.
    #[test]
    fn a_process_that_keeps_no_store_reads_no_list() {
        let store = store_with(
            SYSTEM_APP_PUBLISHERS_FILE,
            &format!("{}\n", "ab".repeat(32)),
        );
        let said = read_kept(store.path(), SYSTEM_APP_PUBLISHERS_FILE, false)
            .expect_err("a process that keeps no store reads no list")
            .to_string();
        assert!(said.contains(SYSTEM_APP_PUBLISHERS_FILE), "{said}");
        assert!(said.contains("only by the device daemon"), "{said}");
        assert_eq!(
            read_kept(store.path(), SYSTEM_APP_PUBLISHERS_FILE, true).expect("the keeper reads it"),
            [[0xab; 32]]
        );
    }

    /// A live device's publishers list is root's alone: no program running as the person, or as
    /// the account a daemon runs as, can add a key to the list a live install reads. An offline
    /// build's own output belongs to root or the account that built it.
    #[test]
    fn a_live_list_is_roots_and_a_development_builds_may_be_its_daemons() {
        // A release build's live device: root alone, never the person or the daemon's account.
        assert!(
            !super::may_own_from(false, false, 1000, 1000),
            "a release live person's own list is not the system's"
        );
        assert!(
            !super::may_own_from(false, false, 0, 1000),
            "nor the daemon account's on a release live device"
        );
        assert!(
            super::may_own_from(false, false, 1000, 0),
            "root owns a live device's list"
        );
        // A development build: its own daemon's account may read the list it wrote, as its
        // environment may point it at that list.
        assert!(
            super::may_own_from(false, true, 1000, 1000),
            "a development daemon reads its own account's list"
        );
        assert!(
            !super::may_own_from(false, true, 1000, 2000),
            "nor another account's"
        );
        // Offline: the build's own account writes the list it will serve, and root may.
        assert!(
            super::may_own_from(true, false, 1000, 1000),
            "an offline build's own account owns its list"
        );
        assert!(
            super::may_own_from(true, false, 1000, 0),
            "root owns an offline build's list too"
        );
        assert!(
            !super::may_own_from(true, false, 1000, 2000),
            "an offline build does not accept another account's list"
        );
    }

    #[test]
    fn a_list_others_may_write_or_a_linked_one_is_refused() {
        let store = store_with(
            SYSTEM_APP_PUBLISHERS_FILE,
            &format!("{}\n", "ab".repeat(32)),
        );
        let list = store.path().join(SYSTEM_APP_PUBLISHERS_FILE);
        std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o666))
            .expect("the list's mode");
        let said = app_publishers_in(store.path())
            .expect_err("a list others may write is refused")
            .to_string();
        assert!(
            said.contains(&list.display().to_string()) && said.contains("uid "),
            "the refusal names the list and its owner: {said}"
        );

        let elsewhere = store_with("planted", &format!("{}\n", "cd".repeat(32)));
        let linked = tempfile::tempdir().expect("a store directory");
        std::os::unix::fs::symlink(
            elsewhere.path().join("planted"),
            linked.path().join(SYSTEM_APP_PUBLISHERS_FILE),
        )
        .expect("the link");
        assert!(
            app_publishers_in(linked.path()).is_err(),
            "a list that is a link to another file is refused"
        );
    }

    /// A list planted by an account that may not own a system store is refused, naming its
    /// owner: here the test's own account, which the judgement is told may own none.
    #[test]
    fn a_planted_list_with_the_wrong_owner_is_refused() {
        use std::os::unix::fs::MetadataExt as _;
        let store = store_with(
            SYSTEM_APP_PUBLISHERS_FILE,
            &format!("{}\n", "ab".repeat(32)),
        );
        let list = store.path().join(SYSTEM_APP_PUBLISHERS_FILE);
        let owner = std::fs::metadata(&list).expect("the list").uid();
        let said = judged_as(store.path(), &list, |uid| uid != owner)
            .expect_err("a list its owner may not have written is refused")
            .to_string();
        assert!(
            said.contains(&list.display().to_string())
                && said.contains(&format!("owned by uid {owner}")),
            "the refusal names the planted list and its owner: {said}"
        );
    }
}
