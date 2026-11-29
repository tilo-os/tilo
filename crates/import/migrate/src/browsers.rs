//! Where a home keeps its browsers, and the passwords each browser saved.
//!
//! [`LOCATIONS`] is the one list of browser installations `tilo migrate review browsers` and an
//! old system's disk ([`crate::old_system`]) read: under the config directory, under the home,
//! inside a Flatpak's own directory, and where Windows and macOS keep them in a home. Every place
//! is looked in on every system, so a Windows or macOS home is read from its disk just as well. [`profiles`] finds the profiles of an installation (a
//! Chromium-family `Default`/`Profile N`, the sections of Firefox's `profiles.ini`);
//! bookmarks and history are read by `browser-continuity`, passwords here ([`saved_logins`]),
//! and the sites each profile is signed in to in [`sign_ins`].
//!
//! A password or cookie read here is held only in wiped memory and handed straight to the vault
//! it is moving to; it is never written, printed or put in a resource.

pub mod sign_ins;

use std::path::{Path, PathBuf};

use zeroize::Zeroizing;

use crate::thunderbird::{LoginsError, SavedLogin};

/// The engine a browser is built on, which decides how its profiles are kept.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Engine {
    Chromium,
    Firefox,
    /// Safari on a Mac: one profile, its directory the home's `Library/Safari`, with its
    /// bookmarks, history and cookies.
    Safari,
}

/// Where an installation's directory is: under the config directory, the home, or a Flatpak's
/// own directory under the home.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Root {
    Config,
    Home,
    /// `~/.var/app/<id>/<path>`.
    Flatpak(&'static str),
    /// A Windows home's `AppData/Local`.
    WindowsLocal,
    /// A Windows home's `AppData/Roaming`.
    WindowsRoaming,
    /// A macOS home's `Library/Application Support`.
    MacSupport,
}

/// One browser installation a home may have.
#[derive(Clone, Copy, Debug)]
pub struct Location {
    pub root: Root,
    /// Its directory under the root.
    pub path: &'static str,
    pub engine: Engine,
    /// The browser's name.
    pub label: &'static str,
}

const fn at(root: Root, path: &'static str, engine: Engine, label: &'static str) -> Location {
    Location {
        root,
        path,
        engine,
        label,
    }
}

/// Every browser installation a home may have.
pub const LOCATIONS: &[Location] = &[
    at(Root::Config, "chromium", Engine::Chromium, "Chromium"),
    at(
        Root::Config,
        "google-chrome",
        Engine::Chromium,
        "Google Chrome",
    ),
    at(
        Root::Config,
        "ungoogled-chromium",
        Engine::Chromium,
        "Ungoogled Chromium",
    ),
    at(
        Root::Config,
        "BraveSoftware/Brave-Browser",
        Engine::Chromium,
        "Brave",
    ),
    at(
        Root::Config,
        "microsoft-edge",
        Engine::Chromium,
        "Microsoft Edge",
    ),
    at(Root::Home, ".mozilla/firefox", Engine::Firefox, "Firefox"),
    at(Root::Home, ".librewolf", Engine::Firefox, "LibreWolf"),
    at(
        Root::Flatpak("org.mozilla.firefox"),
        ".mozilla/firefox",
        Engine::Firefox,
        "Firefox",
    ),
    at(
        Root::Flatpak("org.chromium.Chromium"),
        "config/chromium",
        Engine::Chromium,
        "Chromium",
    ),
    at(
        Root::Flatpak("com.google.Chrome"),
        "config/google-chrome",
        Engine::Chromium,
        "Google Chrome",
    ),
    at(
        Root::Flatpak("io.github.ungoogled_software.ungoogled_chromium"),
        "config/ungoogled-chromium",
        Engine::Chromium,
        "Ungoogled Chromium",
    ),
    at(
        Root::Flatpak("io.gitlab.librewolf-community"),
        ".librewolf",
        Engine::Firefox,
        "LibreWolf",
    ),
    at(
        Root::WindowsLocal,
        "Google/Chrome/User Data",
        Engine::Chromium,
        "Google Chrome",
    ),
    at(
        Root::WindowsLocal,
        "Microsoft/Edge/User Data",
        Engine::Chromium,
        "Microsoft Edge",
    ),
    at(
        Root::WindowsLocal,
        "BraveSoftware/Brave-Browser/User Data",
        Engine::Chromium,
        "Brave",
    ),
    at(
        Root::Flatpak("com.brave.Browser"),
        "config/BraveSoftware/Brave-Browser",
        Engine::Chromium,
        "Brave",
    ),
    at(
        Root::WindowsLocal,
        "Chromium/User Data",
        Engine::Chromium,
        "Chromium",
    ),
    at(
        Root::WindowsLocal,
        "Vivaldi/User Data",
        Engine::Chromium,
        "Vivaldi",
    ),
    at(
        Root::WindowsRoaming,
        "Mozilla/Firefox",
        Engine::Firefox,
        "Firefox",
    ),
    at(
        Root::WindowsRoaming,
        "librewolf",
        Engine::Firefox,
        "LibreWolf",
    ),
    at(
        Root::MacSupport,
        "Google/Chrome",
        Engine::Chromium,
        "Google Chrome",
    ),
    at(
        Root::MacSupport,
        "Microsoft Edge",
        Engine::Chromium,
        "Microsoft Edge",
    ),
    at(
        Root::MacSupport,
        "BraveSoftware/Brave-Browser",
        Engine::Chromium,
        "Brave",
    ),
    at(Root::MacSupport, "Chromium", Engine::Chromium, "Chromium"),
    at(Root::MacSupport, "Vivaldi", Engine::Chromium, "Vivaldi"),
    at(Root::MacSupport, "Firefox", Engine::Firefox, "Firefox"),
    at(Root::Home, "Library/Safari", Engine::Safari, "Safari"),
    at(
        Root::Flatpak("com.microsoft.Edge"),
        "config/microsoft-edge",
        Engine::Chromium,
        "Microsoft Edge",
    ),
];

impl Location {
    /// Its directory, in `home` whose config directory is `config`.
    #[must_use]
    pub fn directory(&self, home: &Path, config: &Path) -> PathBuf {
        match self.root {
            Root::Config => config.join(self.path),
            Root::Home => home.join(self.path),
            Root::Flatpak(app) => home.join(".var/app").join(app).join(self.path),
            Root::WindowsLocal => home.join("AppData/Local").join(self.path),
            Root::WindowsRoaming => home.join("AppData/Roaming").join(self.path),
            Root::MacSupport => home.join("Library/Application Support").join(self.path),
        }
    }

    /// The system that seals a Chromium-family browser's saved passwords here to its own sign-in,
    /// when it is not Linux: Windows (DPAPI) and macOS (its keychain) open them only for the
    /// account signed in to them, so a home read from its disk cannot; that system, running,
    /// reads them ([`runs_here`]).
    #[must_use]
    pub const fn sealed_by(&self) -> Option<&'static str> {
        match (self.engine, self.root) {
            (Engine::Chromium, Root::WindowsLocal) => Some(WINDOWS),
            (Engine::Chromium, Root::MacSupport) => Some(MACOS),
            _ => None,
        }
    }
}

const WINDOWS: &str = "Windows";
const MACOS: &str = "macOS";

/// Whether `system`, as [`Location::sealed_by`] names it, is the one this runs on: the migration
/// that runs on it while the person is signed in opens what it seals.
#[must_use]
pub const fn runs_here(system: &str) -> bool {
    match system.as_bytes() {
        b"Windows" => cfg!(windows),
        b"macOS" => cfg!(target_os = "macos"),
        _ => false,
    }
}

/// One browser profile.
#[derive(Clone, Debug)]
pub struct BrowserProfile {
    /// `Firefox · default-release`.
    pub label: String,
    pub engine: Engine,
    /// The browser's name.
    pub browser: &'static str,
    pub directory: PathBuf,
    /// The system that seals its saved passwords to its own sign-in ([`Location::sealed_by`]).
    pub sealed_by: Option<&'static str>,
}

/// Every profile of every browser installed in `home`, whose config directory is `config`.
#[must_use]
pub fn profiles(home: &Path, config: &Path) -> Vec<BrowserProfile> {
    let mut found = Vec::new();
    for location in LOCATIONS {
        let directory = location.directory(home, config);
        if !std::fs::symlink_metadata(&directory).is_ok_and(|meta| meta.is_dir()) {
            continue;
        }
        match location.engine {
            Engine::Chromium => chromium_profiles(location, &directory, &mut found),
            Engine::Firefox => firefox_profiles(location, &directory, &mut found),
            Engine::Safari => {
                if sign_ins::safari::keeps_cookies(&directory)
                    || ["Bookmarks.plist", "History.db"]
                        .iter()
                        .any(|file| directory.join(file).is_file())
                {
                    found.push(BrowserProfile {
                        label: location.label.to_owned(),
                        engine: Engine::Safari,
                        browser: location.label,
                        directory,
                        sealed_by: None,
                    });
                }
            }
        }
    }
    found
}

fn chromium_profiles(location: &Location, directory: &Path, found: &mut Vec<BrowserProfile>) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name == "Default" || name.starts_with("Profile "))
        .collect();
    names.sort();
    for name in names {
        let profile = directory.join(&name);
        if [
            "Bookmarks",
            "History",
            "Login Data",
            "Cookies",
            "Network/Cookies",
        ]
        .iter()
        .any(|file| profile.join(file).is_file())
        {
            found.push(BrowserProfile {
                label: format!("{} · {name}", location.label),
                engine: Engine::Chromium,
                browser: location.label,
                directory: profile,
                sealed_by: location.sealed_by(),
            });
        }
    }
}

fn firefox_profiles(location: &Location, directory: &Path, found: &mut Vec<BrowserProfile>) {
    let Ok(ini) = std::fs::read_to_string(directory.join("profiles.ini")) else {
        return;
    };
    for (name, path, relative) in firefox_sections(&ini) {
        let name = if name.is_empty() { path.clone() } else { name };
        let profile = if relative == Some(true) {
            directory.join(&path)
        } else {
            PathBuf::from(&path)
        };
        if ["places.sqlite", "logins.json", "cookies.sqlite"]
            .iter()
            .any(|file| profile.join(file).is_file())
        {
            found.push(BrowserProfile {
                label: format!("{} · {name}", location.label),
                engine: Engine::Firefox,
                browser: location.label,
                directory: profile,
                sealed_by: None,
            });
        }
    }
}

/// Each `[Profile…]` section of a Firefox `profiles.ini`: its name (empty when it has none),
/// its path, and whether the path is relative to the ini's directory (`IsRelative=1`; `None`
/// when the section does not say). A section without a path is left out.
#[must_use]
pub fn firefox_sections(ini: &str) -> Vec<(String, String, Option<bool>)> {
    let mut sections = Vec::new();
    let mut current: Option<(String, Option<String>, Option<bool>)> = None;
    let mut flush = |current: &mut Option<(String, Option<String>, Option<bool>)>| {
        if let Some((name, Some(path), relative)) = current.take() {
            sections.push((name, path, relative));
        }
    };
    for line in ini.lines().map(str::trim) {
        if line.starts_with('[') && line.ends_with(']') {
            flush(&mut current);
            current = line
                .starts_with("[Profile")
                .then(|| (String::new(), None, None));
        } else if let Some((key, value)) = line.split_once('=')
            && let Some((name, path, relative)) = current.as_mut()
        {
            let value = value.trim();
            match key.trim() {
                "Name" => value.clone_into(name),
                "Path" => *path = Some(value.to_owned()),
                "IsRelative" => *relative = Some(value == "1"),
                _ => {}
            }
        }
    }
    flush(&mut current);
    sections
}

/// The largest password database read.
const MAX_LOGIN_DATABASE_BYTES: u64 = 64 * 1024 * 1024;
/// The most saved logins one profile is read for.
const MAX_LOGINS: usize = 10_000;

/// The passwords `profile` saved, decrypted: Firefox's through NSS (as Thunderbird's), a
/// Chromium-family browser's from `Login Data` with its `OSCrypt` key.
///
/// # Errors
/// See [`LoginsError`]: none saved, a primary password the person has to type, or unreadable.
pub fn saved_logins(profile: &BrowserProfile) -> Result<Vec<SavedLogin>, LoginsError> {
    match profile.engine {
        Engine::Firefox => {
            let read = |name: &str| {
                bounded_read(
                    &profile.directory.join(name),
                    crate::thunderbird::logins::MAX_NSS_FILE_BYTES,
                )
            };
            let logins = match read("logins.json") {
                Ok(bytes) => bytes,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Err(LoginsError::NoneSaved);
                }
                Err(error) => return Err(LoginsError::Unreadable(error.to_string())),
            };
            let key4 = read("key4.db")
                .map_err(|error| LoginsError::Unreadable(format!("key4.db: {error}")))?;
            crate::thunderbird::logins::nss_logins(&logins, &key4)
        }
        Engine::Chromium => chromium_logins(profile),
        Engine::Safari => Err(LoginsError::Unreadable(
            "macOS keeps Safari's passwords in its keychain, which opens only on that Mac: \
             export them there (File > Export > Passwords)"
                .to_owned(),
        )),
    }
}

fn bounded_read(path: &Path, limit: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(limit.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(std::io::Error::other(
            "larger than a browser's file is read",
        ));
    }
    Ok(bytes)
}

/// A Chromium-family profile's `Login Data`, each password decrypted with its `OSCrypt` key:
/// on Linux, `v10` with Chromium's fixed one and `v11` with the one the system keyring keeps for
/// the brand; on Windows, with the key `Local State` keeps sealed to the account; on macOS, with
/// the one the keychain keeps for the brand. A browser that seals its passwords to itself as
/// well (Chrome's `v20`, on Windows) keeps them from every other program.
fn chromium_logins(profile: &BrowserProfile) -> Result<Vec<SavedLogin>, LoginsError> {
    let v10 = tilo_seal::compat::chromium_oscrypt_key(b"peanuts");
    let mut v11: Option<Option<Zeroizing<[u8; 16]>>> = None;
    let mut system_key: Option<Option<SystemKey>> = None;
    let mut found = Vec::new();
    let mut locked = false;
    let mut to_itself = false;
    for (origin, username, sealed) in chromium_login_rows(profile)? {
        let Some((prefix, ciphertext)) = sealed.split_at_checked(3) else {
            continue;
        };
        let opened = match (prefix, profile.sealed_by) {
            (b"v20", _) => {
                to_itself = true;
                continue;
            }
            (b"v10" | b"v11", Some(_)) => {
                let key = system_key.get_or_insert_with(|| system_key_of(profile));
                match key {
                    Some(SystemKey::Windows(key)) => {
                        tilo_seal::compat::chromium_windows_plaintext(key, ciphertext)
                    }
                    Some(SystemKey::Mac(key)) => {
                        tilo_seal::compat::chromium_oscrypt_plaintext(key, ciphertext)
                    }
                    None => {
                        locked = true;
                        continue;
                    }
                }
            }
            (b"v10", None) => tilo_seal::compat::chromium_oscrypt_plaintext(&v10, ciphertext),
            (b"v11", None) => {
                let key = v11.get_or_insert_with(|| keyring_key(profile));
                let Some(key) = key.as_ref() else {
                    locked = true;
                    continue;
                };
                tilo_seal::compat::chromium_oscrypt_plaintext(key, ciphertext)
            }
            _ => continue,
        };
        let Ok(plaintext) = opened else {
            continue;
        };
        let Ok(password) = String::from_utf8(plaintext.to_vec()) else {
            continue;
        };
        found.push(SavedLogin {
            origin,
            username,
            password: Zeroizing::new(password),
        });
    }
    if found.is_empty() {
        return Err(if to_itself {
            LoginsError::Unreadable(format!(
                "{} keeps its saved passwords to itself; export them from its password settings \
                 and import the file in Passwords",
                profile.browser
            ))
        } else if locked {
            LoginsError::Locked
        } else {
            LoginsError::NoneSaved
        });
    }
    Ok(found)
}

/// Each sign-in a Chromium-family profile's `Login Data` keeps: its site, its user name and its
/// password as the browser sealed it.
fn chromium_login_rows(
    profile: &BrowserProfile,
) -> Result<Vec<(String, String, Vec<u8>)>, LoginsError> {
    use std::io::Write as _;
    let unreadable = |what: &str| LoginsError::Unreadable(format!("Login Data: {what}"));
    let bytes = match bounded_read(
        &profile.directory.join("Login Data"),
        MAX_LOGIN_DATABASE_BYTES,
    ) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(LoginsError::NoneSaved);
        }
        Err(error) => return Err(unreadable(&error.to_string())),
    };
    // The browser may hold the database open; a copy reads as it was.
    let mut copy = tempfile::Builder::new()
        .prefix("tilo-browser-logins-")
        .tempfile()
        .map_err(|error| unreadable(&error.to_string()))?;
    copy.write_all(&bytes)
        .and_then(|()| copy.flush())
        .map_err(|error| unreadable(&error.to_string()))?;
    let connection = rusqlite::Connection::open_with_flags(
        copy.path(),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY | rusqlite::OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(|_| unreadable("not a database"))?;
    let mut statement = connection
        .prepare("SELECT origin_url, username_value, password_value FROM logins WHERE blacklisted_by_user = 0")
        .map_err(|_| unreadable("no logins table"))?;
    let rows = statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, Vec<u8>>(2)?,
            ))
        })
        .map_err(|_| unreadable("no logins table"))?;
    Ok(rows.filter_map(Result::ok).take(MAX_LOGINS).collect())
}

/// The key the system a browser runs on keeps its passwords under, opened for the account
/// signed in to it.
enum SystemKey {
    /// The AES-256-GCM key `Local State` keeps, which DPAPI unsealed.
    Windows(Zeroizing<[u8; tilo_seal::compat::CHROMIUM_WINDOWS_KEY_LEN]>),
    /// The AES-128-CBC key made from the password the keychain keeps for the browser.
    Mac(Zeroizing<[u8; 16]>),
}

/// The key `profile`'s browser keeps its passwords under on the system this runs on, when that
/// is the system that seals them and it opens them for the account running this.
fn system_key_of(profile: &BrowserProfile) -> Option<SystemKey> {
    match profile.sealed_by {
        Some(system) if runs_here(system) && system == WINDOWS => {
            windows_key(profile).map(SystemKey::Windows)
        }
        Some(system) if runs_here(system) && system == MACOS => {
            mac_key(profile).map(SystemKey::Mac)
        }
        _ => None,
    }
}

/// The key the browser's `Local State`, beside its profiles, keeps sealed to the account.
fn windows_key(
    profile: &BrowserProfile,
) -> Option<Zeroizing<[u8; tilo_seal::compat::CHROMIUM_WINDOWS_KEY_LEN]>> {
    use base64::Engine as _;
    let state = bounded_read(&profile.directory.parent()?.join("Local State"), 16 << 20).ok()?;
    let state: serde_json::Value = serde_json::from_slice(&state).ok()?;
    let encoded = state.pointer("/os_crypt/encrypted_key")?.as_str()?;
    let sealed = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .ok()?;
    let unsealed = dpapi_unseal(sealed.strip_prefix(b"DPAPI")?)?;
    let mut key = Zeroizing::new([0_u8; tilo_seal::compat::CHROMIUM_WINDOWS_KEY_LEN]);
    (unsealed.len() == key.len()).then(|| key.copy_from_slice(&unsealed))?;
    Some(key)
}

/// `sealed` opened by DPAPI for the account running this, through Windows' own `ProtectedData`.
#[cfg(windows)]
fn dpapi_unseal(sealed: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    use base64::Engine as _;
    let mut command = std::process::Command::new("powershell.exe");
    command.args(["-NoProfile", "-NonInteractive", "-Command", DPAPI_UNSEAL]);
    let input = base64::engine::general_purpose::STANDARD.encode(sealed);
    let output = bounded_command::run_prepared(
        command,
        Some(input.as_bytes()),
        4096,
        std::time::Duration::from_secs(20),
    )
    .ok()?;
    let printed = Zeroizing::new(output.stdout);
    if !output.status.success() {
        return None;
    }
    base64::engine::general_purpose::STANDARD
        .decode(std::str::from_utf8(&printed).ok()?.trim())
        .ok()
        .map(Zeroizing::new)
}

#[cfg(not(windows))]
fn dpapi_unseal(_: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    None
}

/// Windows' own unsealing of the value on standard input, for the account signed in.
#[cfg(windows)]
const DPAPI_UNSEAL: &str = r#"
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Security
$sealed = [Convert]::FromBase64String([Console]::In.ReadToEnd().Trim())
$open = [System.Security.Cryptography.ProtectedData]::Unprotect($sealed, $null, 'CurrentUser')
[Console]::Out.Write([Convert]::ToBase64String($open))
"#;

/// The key made from the password the keychain keeps for `profile`'s browser (`Chrome Safe
/// Storage`), which macOS hands over once the person allows it.
#[cfg(target_os = "macos")]
fn mac_key(profile: &BrowserProfile) -> Option<Zeroizing<[u8; 16]>> {
    let service = match profile.browser {
        "Google Chrome" => "Chrome Safe Storage",
        "Chromium" => "Chromium Safe Storage",
        "Brave" => "Brave Safe Storage",
        "Microsoft Edge" => "Microsoft Edge Safe Storage",
        "Vivaldi" => "Vivaldi Safe Storage",
        "Opera" => "Opera Safe Storage",
        _ => return None,
    };
    let mut command = std::process::Command::new("/usr/bin/security");
    command.args(["find-generic-password", "-w", "-s", service]);
    let output =
        bounded_command::run_prepared(command, None, 4096, std::time::Duration::from_secs(120))
            .ok()?;
    let printed = Zeroizing::new(output.stdout);
    if !output.status.success() {
        return None;
    }
    let password = std::str::from_utf8(&printed).ok()?.trim_end_matches('\n');
    Some(tilo_seal::compat::chromium_mac_oscrypt_key(
        password.as_bytes(),
    ))
}

#[cfg(not(target_os = "macos"))]
fn mac_key(_: &BrowserProfile) -> Option<Zeroizing<[u8; 16]>> {
    None
}

/// The `v11` key the system keyring keeps for `profile`'s browser, when it keeps one and the
/// browser is one whose keyring entry is known.
#[cfg(target_os = "linux")]
fn keyring_key(profile: &BrowserProfile) -> Option<Zeroizing<[u8; 16]>> {
    use tilo_secrets::owner_migration::{ChromiumBrand, ChromiumKey};
    let brand = match profile.browser {
        "Google Chrome" => ChromiumBrand::Chrome,
        "Chromium" | "Ungoogled Chromium" => ChromiumBrand::Chromium,
        "Brave" => ChromiumBrand::Brave,
        "Microsoft Edge" => ChromiumBrand::Edge,
        _ => return None,
    };
    let directory = std::fs::File::open(&profile.directory).ok()?;
    let password = ChromiumKey::new(&directory, brand)
        .ok()?
        .read_blocking()
        .ok()??;
    Some(tilo_seal::compat::chromium_oscrypt_key(password.expose()))
}

#[cfg(not(target_os = "linux"))]
fn keyring_key(_: &BrowserProfile) -> Option<Zeroizing<[u8; 16]>> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_home_s_safari_is_one_profile_whose_passwords_stay_in_the_keychain() {
        let home = tempfile::tempdir().unwrap();
        let safari = home.path().join("Library/Safari");
        std::fs::create_dir_all(&safari).unwrap();
        std::fs::write(safari.join("Bookmarks.plist"), b"").unwrap();
        let found = profiles(home.path(), &home.path().join(".config"));
        let [profile] = found.as_slice() else {
            panic!("one Safari: {found:?}");
        };
        assert_eq!(
            (profile.label.as_str(), profile.engine),
            ("Safari", Engine::Safari)
        );
        // What Safari kept stays in the Mac's keychain, which opens only on that Mac: the
        // migration says so rather than reading it as nothing saved.
        let error = saved_logins(profile).expect_err("Safari's passwords stay in its keychain");
        assert!(
            matches!(&error, LoginsError::Unreadable(why) if why.contains("keychain")),
            "{error:?}"
        );
    }

    #[test]
    fn a_firefox_index_names_each_profile_and_where_it_is() {
        let ini = "[Install4F96D1932A9F858E]\nDefault=x.default-release\n\n\
                   [Profile1]\nName=default\nIsRelative=1\nPath=y.default\n\n\
                   [Profile0]\nName=default-release\nIsRelative=0\nPath=/data/ff\n\n[General]\nVersion=2\n";
        assert_eq!(
            firefox_sections(ini),
            [
                ("default".to_owned(), "y.default".to_owned(), Some(true)),
                (
                    "default-release".to_owned(),
                    "/data/ff".to_owned(),
                    Some(false)
                ),
            ]
        );
    }

    #[test]
    fn a_chromium_profiles_v10_passwords_open_with_chromiums_fixed_key() {
        let home = tempfile::tempdir().unwrap();
        let profile = home.path().join(".config/chromium/Default");
        std::fs::create_dir_all(&profile).unwrap();
        let connection = rusqlite::Connection::open(profile.join("Login Data")).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE logins (origin_url TEXT, username_value TEXT, \
                 password_value BLOB, blacklisted_by_user INTEGER);",
            )
            .unwrap();
        let key = tilo_seal::compat::chromium_oscrypt_key(b"peanuts");
        let mut sealed = b"v10".to_vec();
        sealed.extend(tilo_seal::compat::chromium_oscrypt_ciphertext(&key, b"hunter2").unwrap());
        connection
            .execute(
                "INSERT INTO logins VALUES ('https://example.com/', 'ada', ?1, 0)",
                [sealed],
            )
            .unwrap();
        drop(connection);
        let found = profiles(home.path(), &home.path().join(".config"));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].label, "Chromium · Default");
        let logins = saved_logins(&found[0]).unwrap();
        assert_eq!(logins.len(), 1);
        assert_eq!(logins[0].username, "ada");
        assert_eq!(logins[0].password.as_str(), "hunter2");
    }
}
