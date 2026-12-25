//! Wi-Fi, SSH login keys and identity, written onto the disk an install writes.
//!
//! The profile records the network name and whether to enroll; the passphrase, the
//! login keys and the human root secret never enter it.

use std::fs::{self, File, OpenOptions};
use std::io::ErrorKind::{NotADirectory, NotFound};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tilo_identity::store::{identity_dir_from_env, identity_stores, is_secret_file, secrets_dir};

use crate::backend::profile::PROFILE_BLOCK_SIZE;
use crate::model::InstallProfile;

pub const SETUP_HANDOFF_HEADER_SIZE: u64 = 4096;
pub const SETUP_HANDOFF_MAGIC: &str = "TILO_SETUP_HANDOFF_V1";

#[derive(Clone, Debug)]
pub struct StagedHandoff {
    pub root: PathBuf,
}

impl StagedHandoff {
    pub fn path(&self) -> &Path {
        &self.root
    }
}

pub fn stage_setup_handoff(
    profile: &InstallProfile,
    wifi_psk: &str,
) -> Result<Option<StagedHandoff>, String> {
    let needs_wifi = !profile.wifi_ssid.trim().is_empty();
    let needs_identity = profile.enroll_local_identity;
    if !needs_wifi && !needs_identity && profile.purpose == "computer" {
        return Ok(None);
    }
    if needs_wifi && wifi_psk.is_empty() {
        return Err("A Wi-Fi password is required when a network name is set.".into());
    }
    let root = prepare_handoff_root()?;
    if let Err(error) = apply_setup_handoff(&root, profile, wifi_psk) {
        let _ = fs::remove_dir_all(&root);
        return Err(error);
    }
    Ok(Some(StagedHandoff { root }))
}

pub fn stage_access_handoff(
    profile: &InstallProfile,
    wifi_psk: &str,
    ssh_public_keys: &str,
    name_target: bool,
) -> Result<Option<StagedHandoff>, String> {
    let ssid = profile.wifi_ssid.trim();
    let needs_wifi = !ssid.is_empty();
    let needs_key = !ssh_public_keys.trim().is_empty();
    let hostname = chosen_hostname(profile).filter(|_| name_target);
    if !needs_wifi
        && !needs_key
        && hostname.is_none()
        && !(name_target && profile.purpose == "server")
    {
        return Ok(None);
    }
    if needs_wifi && wifi_psk.is_empty() {
        return Err("A Wi-Fi password is required when a network name is set.".into());
    }
    validate_bringup_ssh_key(ssh_public_keys)?;
    let root = prepare_handoff_root()?;
    let staged = (|| {
        if name_target {
            write_install_purpose(&root, profile)?;
        }
        if needs_wifi {
            write_wifi_connection(&root, ssid, wifi_psk)?;
        }
        if let Some(hostname) = hostname {
            write_hostname(&root, hostname)?;
        }
        install_bringup_ssh_key(&root, ssh_public_keys)
    })();
    if let Err(error) = staged {
        let _ = fs::remove_dir_all(&root);
        return Err(error);
    }
    Ok(Some(StagedHandoff { root }))
}

pub const BRINGUP_SSH_KEY: &str = "etc/tilo/bringup-ssh.pub";

pub(crate) fn chosen_hostname(profile: &InstallProfile) -> Option<&str> {
    let hostname = profile.hostname.trim();
    (!hostname.is_empty() && hostname != crate::model::DEFAULT_HOSTNAME).then_some(hostname)
}

fn write_hostname(root: &Path, hostname: &str) -> Result<(), String> {
    if !install_profile_model::valid_hostname(hostname) {
        return Err(
            "Hostname must be 1–63 letters, numbers or hyphens, without a hyphen at either end."
                .into(),
        );
    }
    let etc = root.join("etc");
    fs::create_dir_all(&etc).map_err(|error| error.to_string())?;
    let path = etc.join("hostname");
    fs::write(&path, format!("{hostname}\n")).map_err(|error| error.to_string())?;
    set_mode(&path, 0o644).map_err(|error| error.to_string())
}

pub const ACCOUNT_HOME_FILES: &str = "account-home";

/// A file name the account's home can take: one path component, not hidden,
/// and nothing a shell or an `ls` would misread.
pub(crate) fn home_file_name_is_safe(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && !name.starts_with('.')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
}

pub fn stage_account_home_file(root: &Path, name: &str, contents: &[u8]) -> Result<(), String> {
    if !home_file_name_is_safe(name) {
        return Err(format!(
            "{name:?} is not a plain file name for the account's home"
        ));
    }
    let dir = root.join(ACCOUNT_HOME_FILES);
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join(name);
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("{name}: {error}"))?;
    file.write_all(contents)
        .map_err(|error| error.to_string())?;
    set_mode(&path, 0o644).map_err(|error| error.to_string())
}

/// The staged folder naming what a person brings from this computer on the installer medium:
/// the system it runs (`system`), their account's name on it (`person`) and the folders
/// (`folders`, one path a line). It is read as the medium is written and never packed into the
/// handoff itself: the folders go onto the medium as one stream of their own.
pub const BROUGHT_STAGE: &str = "account-brought";
/// The handoff's note of where on the medium the brought folders lie: `offset length sha256`.
pub const BROUGHT_NOTE: &str = "etc/tilo/brought-folders";
/// What the note takes in the handoff at most, its record's path and length included.
const BROUGHT_NOTE_ROOM: u64 = 512;
/// Where on the medium the stream of brought folders starts: the first boundary of this size
/// past the image.
const BROUGHT_ALIGN: u64 = 1 << 20;

// This is a directory in a tar archive, never a login or a shell argument.
// Keep the spelling of the old profile, including spaces and Unicode.
fn transfer_person(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && name.trim() == name
        && !name.starts_with('.')
        && !name.contains(['/', '\\', ':'])
        && !name.contains(char::is_control)
}

/// Stage `folders` of `person`'s home on `system` (`Windows`, `macOS` or `Linux`) under `root`
/// to be brought on the installer medium. Each is a folder, under its own plain name, and no two
/// share one.
///
/// # Errors
/// A system Tilo does not bring folders from, a name that is no plain name, a folder that is
/// not one, or the stage cannot be written.
pub fn stage_brought_folders(
    root: &Path,
    system: &str,
    person: &str,
    folders: &[PathBuf],
) -> Result<(), String> {
    if !matches!(system, "Windows" | "macOS" | "Linux") {
        return Err(format!("{system} is no system Tilo brings folders from"));
    }
    if !transfer_person(person) {
        return Err(format!("{person:?} is not a plain account name"));
    }
    check_brought_folders(folders)?;
    let mut listed = String::new();
    for folder in folders {
        listed.push_str(&folder.to_string_lossy());
        listed.push('\n');
    }
    let identity = identity_dir_from_env().unwrap_or_default();
    let dir = root.join(BROUGHT_STAGE);
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    for (file, text) in [
        ("system", format!("{system}\n")),
        ("person", format!("{person}\n")),
        ("identity", format!("{}\n", identity.display())),
        ("folders", listed),
    ] {
        fs::write(dir.join(file), text).map_err(|error| error.to_string())?;
    }
    Ok(())
}

/// Refuse `folders` unless each is a folder with a plain name and path, and no two share a name:
/// each lands in the new account's home under its own name.
///
/// # Errors
/// Says which folder is refused, and why.
pub fn check_brought_folders(folders: &[PathBuf]) -> Result<(), String> {
    let mut names = std::collections::BTreeSet::new();
    for folder in folders {
        let name = folder
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.is_empty() && !name.starts_with('.'))
            .ok_or_else(|| format!("{} has no plain folder name", folder.display()))?;
        let meta = fs::symlink_metadata(folder)
            .map_err(|error| format!("Cannot open {}: {error}", folder.display()))?;
        if meta.is_symlink() {
            return Err(format!(
                "Choose the folder itself instead of a link: {}",
                folder.display()
            ));
        }
        if !meta.is_dir() {
            return Err(format!("{} is not a folder", folder.display()));
        }
        if !names.insert(name.to_owned()) {
            return Err(format!("Two folders are called {name}: bring one of them"));
        }
        if folder
            .to_str()
            .is_none_or(|path| path.contains(['\n', '\r']))
        {
            return Err(format!("{} has no plain path", folder.display()));
        }
    }
    Ok(())
}

/// Each of `folders` with how much of the installer drive it takes once streamed: its files and
/// folders as the stream holds them, links left out. Refused as [`check_brought_folders`] refuses.
///
/// # Errors
/// As [`check_brought_folders`], a folder that does not read, and one that holds or lies in an
/// identity directory that keeps secrets.
pub fn brought_sizes(folders: &[PathBuf]) -> Result<Vec<(PathBuf, u64)>, String> {
    Brought {
        system: this_system().to_owned(),
        person: this_person().unwrap_or_default(),
        identity: identity_dir_from_env().unwrap_or_default(),
        folders: folders.to_vec(),
    }
    .sizes(&|| false)
    .map_err(|error| error.to_string())
}

/// What a drive needs beside the image for brought folders of `size` in all: the stream, the gap
/// that puts it on a boundary and the room of its note.
#[must_use]
pub fn brought_room(size: u64) -> u64 {
    if size == 0 {
        return 0;
    }
    // Beside the folders, the stream holds the file naming their system, the folders above
    // them and its end.
    // The profile name can itself need a GNU long-name record.
    size.saturating_add(
        BROUGHT_ALIGN + BROUGHT_NOTE_ROOM + SETUP_HANDOFF_HEADER_SIZE + 8 * TAR_BLOCK,
    )
}

/// The system this computer runs, as the new computer's migration names the one folders come from.
#[must_use]
pub fn this_system() -> &'static str {
    if cfg!(target_os = "windows") {
        "Windows"
    } else if cfg!(target_os = "macos") {
        "macOS"
    } else {
        "Linux"
    }
}

/// The account name of the person this Imager runs for: the name of their home folder, which
/// brought folders sit under as they did here.
#[must_use]
pub fn this_person() -> Option<String> {
    ["HOME", "USERPROFILE"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(PathBuf::from)
        .find_map(|home| home.file_name()?.to_str().map(str::to_owned))
        .filter(|name| transfer_person(name))
}

/// One block of the tar stream: every header, and the unit a file's content is padded to.
const TAR_BLOCK: u64 = 512;

/// What a stage brings along, as [`stage_brought_folders`] staged it.
struct Brought {
    system: String,
    person: String,
    /// The person's identity directory, whose key files no brought file may be.
    identity: PathBuf,
    folders: Vec<PathBuf>,
}

impl Brought {
    fn read(dir: &Path) -> io::Result<Self> {
        let line = |file: &str| -> io::Result<String> {
            Ok(fs::read_to_string(dir.join(file))?.trim().to_owned())
        };
        let person = line("person")?;
        if !transfer_person(&person) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "invalid transfer profile name",
            ));
        }
        Ok(Self {
            system: line("system")?,
            person,
            identity: line("identity")?.into(),
            folders: fs::read_to_string(dir.join("folders"))?
                .lines()
                .filter(|line| !line.is_empty())
                .map(PathBuf::from)
                .collect(),
        })
    }

    fn home(&self) -> PathBuf {
        Path::new(if self.system == "Linux" {
            "home"
        } else {
            "Users"
        })
        .join(&self.person)
    }

    fn prefix<W: Write>(&self, builder: &mut tar::Builder<W>) -> io::Result<()> {
        let named = format!("{}\n", self.system);
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(0o644);
        header.set_size(named.len() as u64);
        builder.append_data(&mut header, "brought-from", named.as_bytes())?;
        let home = self.home();
        append_folder(
            builder,
            home.parent().expect("archive home has a parent"),
            None,
        )?;
        append_folder(builder, &home, None)
    }

    // Ask the writer's GNU tar encoder for the full header length, including
    // long-name records. Reuse one buffer, without reading any file bodies.
    fn sizes(&self, cancelled: &dyn Fn() -> bool) -> io::Result<Vec<(PathBuf, u64)>> {
        check_brought_folders(&self.folders).map_err(io::Error::other)?;
        let keys = key_inodes(&self.identity);
        let mut headers = tar::Builder::new(Vec::new());
        let mut sizes = Vec::with_capacity(self.folders.len());
        for folder in &self.folders {
            let mut size = 0u64;
            self.visit(folder, None, cancelled, |from, to, meta| {
                headers.get_mut().clear();
                append_folder(&mut headers, to, None)?;
                let bytes = if meta.is_file() {
                    refuse_secret_file(from, meta, &keys).map_err(io::Error::other)?;
                    meta.len()
                } else {
                    0
                };
                size = bytes
                    .checked_next_multiple_of(TAR_BLOCK)
                    .and_then(|n| n.checked_add(headers.get_ref().len() as u64))
                    .and_then(|n| size.checked_add(n))
                    .ok_or_else(too_big)?;
                Ok(())
            })?;
            sizes.push((folder.clone(), size));
        }
        Ok(sizes)
    }

    // Both passes use the same names, link policy and identity exclusions.
    // The elevated writer additionally checks ownership and rechecks open files.
    fn visit(
        &self,
        folder: &Path,
        owner: Option<u32>,
        cancelled: &dyn Fn() -> bool,
        mut entry: impl FnMut(&Path, &Path, &fs::Metadata) -> io::Result<()>,
    ) -> io::Result<()> {
        let name = folder
            .file_name()
            .ok_or_else(|| io::Error::other("a brought folder has no name"))?;
        refuse_identity_above(folder).map_err(io::Error::other)?;
        let mut stack = vec![(folder.to_owned(), self.home().join(name))];
        while let Some((from, to)) = stack.pop() {
            check_cancelled(cancelled)?;
            let meta = fs::symlink_metadata(&from)?;
            if !meta.is_dir() || !owned(&meta, owner) {
                if from == folder {
                    return Err(io::Error::other(format!(
                        "The selected folder is no longer available: {}",
                        from.display()
                    )));
                }
                continue;
            }
            refuse_identity_dir(folder, &from).map_err(io::Error::other)?;
            entry(&from, &to, &meta)?;
            let mut entries: Vec<_> = fs::read_dir(&from)?.collect::<Result<_, _>>()?;
            entries.sort_by_key(fs::DirEntry::file_name);
            for child in entries.into_iter().rev() {
                check_cancelled(cancelled)?;
                let path = child.path();
                let archived = to.join(child.file_name());
                let kind = child.file_type()?;
                if kind.is_dir() {
                    stack.push((path, archived));
                } else if kind.is_file() {
                    let meta = child.metadata()?;
                    if meta.is_file() && owned(&meta, owner) {
                        entry(&path, &archived, &meta)?;
                    }
                }
            }
        }
        Ok(())
    }
}

/// Where the stream of brought folders goes on the medium: from `at`, at most `limit` bytes,
/// each hashed as it is written.
struct BroughtStream<'a> {
    file: &'a mut File,
    written: u64,
    limit: u64,
    digest: Sha256,
}

impl Write for BroughtStream<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let len = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
        if len > self.limit - self.written {
            return Err(too_big());
        }
        self.file.write_all(bytes)?;
        self.digest.update(bytes);
        self.written = self.written.saturating_add(len);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// Write the folders `brought` names onto `file` from `at` as one tar stream, at most `limit`
/// bytes, laid out as their system keeps them (`Users/<person>/<folder>`) beside the file
/// `brought-from` naming it, and answer its length and SHA-256. Only folders and regular files
/// are taken; a link could point anywhere. Run with more rights than its person (as the
/// write helper is), it takes only what `owner` owns, so a path cannot reach what its person
/// could not read.
fn stream_brought(
    file: &mut File,
    at: u64,
    limit: u64,
    brought: &Brought,
    owner: Option<u32>,
) -> io::Result<(u64, String)> {
    file.seek(SeekFrom::Start(at))?;
    let mut builder = tar::Builder::new(BroughtStream {
        file,
        written: 0,
        limit,
        digest: Sha256::new(),
    });
    brought.prefix(&mut builder)?;
    let keys = key_inodes(&brought.identity);
    for folder in &brought.folders {
        brought.visit(folder, owner, &|| false, |from, to, meta| {
            if meta.is_dir() {
                append_folder(&mut builder, to, Some(meta))
            } else {
                append_file(&mut builder, from, to, owner, &keys)
            }
        })?;
    }
    let stream = builder.into_inner()?;
    Ok((stream.written, hex::encode(stream.digest.finalize())))
}

fn append_folder<W: Write>(
    builder: &mut tar::Builder<W>,
    path: &Path,
    meta: Option<&fs::Metadata>,
) -> io::Result<()> {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_mode(0o755);
    header.set_size(0);
    if let Some(mtime) = meta.and_then(modified) {
        header.set_mtime(mtime);
    }
    builder.append_data(&mut header, path, io::empty())
}

/// Append the regular file `from` as `to`, opened without following a link and checked again
/// once open, so one swapped in after it was listed is not read either.
fn append_file<W: Write>(
    builder: &mut tar::Builder<W>,
    from: &Path,
    to: &Path,
    owner: Option<u32>,
    keys: &Keys,
) -> io::Result<()> {
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let changed = || {
        io::Error::other(crate::setup::strings::t_args(
            "imager-transfer-changed",
            &[("file", arg(from))],
        ))
    };
    let file = options.open(from).map_err(|error| {
        io::Error::new(
            error.kind(),
            crate::setup::strings::t_args(
                "imager-transfer-unreadable",
                &[
                    ("file", arg(from)),
                    ("error", error.to_string().as_str().into()),
                ],
            ),
        )
    })?;
    let meta = file.metadata()?;
    if !meta.is_file() || !owned(&meta, owner) {
        return Err(changed());
    }
    refuse_secret_file(from, &meta, keys).map_err(io::Error::other)?;
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(meta.len());
    if let Some(mtime) = modified(&meta) {
        header.set_mtime(mtime);
    }
    // tar trusts the declared length, even on an early EOF. A short entry
    // would make the extractor consume the following header as file data.
    let mut body = file.take(meta.len());
    builder.append_data(&mut header, to, &mut body)?;
    let after = body.get_ref().metadata()?;
    if body.limit() != 0
        || after.len() != meta.len()
        || after.modified().ok() != meta.modified().ok()
    {
        return Err(changed());
    }
    Ok(())
}

fn modified(meta: &fs::Metadata) -> Option<u64> {
    meta.modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|since| since.as_secs())
}

/// Whether `meta` is of something `owner` owns; anything, with no owner to check.
fn owned(meta: &fs::Metadata, owner: Option<u32>) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        owner.is_none_or(|owner| meta.uid() == owner)
    }
    #[cfg(not(unix))]
    {
        let _ = (meta, owner);
        true
    }
}

/// Whose files a write may bring along: with more rights than the person whose stage it writes
/// (the write helper runs as root), only theirs, the stage's owner's.
fn brought_owner(staged: &Path) -> io::Result<Option<u32>> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if rustix::process::geteuid().is_root() {
            return Ok(Some(fs::metadata(staged)?.uid()));
        }
    }
    let _ = staged;
    Ok(None)
}

pub fn install_bringup_ssh_key(root: &Path, ssh_public_keys: &str) -> Result<(), String> {
    let Some(line) = bringup_ssh_key_lines(ssh_public_keys)? else {
        return Ok(());
    };
    let path = root.join(BRINGUP_SSH_KEY);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    fs::write(&path, line).map_err(|error| error.to_string())?;
    set_mode(&path, 0o644).map_err(|error| error.to_string())
}

const MAX_BRINGUP_SSH_KEYS: usize = 16;

const REFUSED_SSH_KEY: &str =
    "Each SSH key must be one public key per line: its type, the key, and an optional comment.";

/// Accept nothing, or OpenSSH public keys of a type the installer admits,
/// one per line, with no `authorized_keys` options.
pub fn validate_bringup_ssh_key(ssh_public_keys: &str) -> Result<(), String> {
    bringup_ssh_key_lines(ssh_public_keys).map(|_| ())
}

fn bringup_ssh_key_lines(text: &str) -> Result<Option<String>, String> {
    if text.contains("PRIVATE KEY") {
        return Err(REFUSED_SSH_KEY.into());
    }
    let mut keys = String::new();
    let mut count = 0;
    for line in text.lines().filter(|line| !line.trim().is_empty()) {
        count += 1;
        if count > MAX_BRINGUP_SSH_KEYS {
            return Err(format!(
                "At most {MAX_BRINGUP_SSH_KEYS} SSH keys can be added."
            ));
        }
        keys.push_str(&bringup_ssh_key_line(line)?);
    }
    Ok((count > 0).then_some(keys))
}

fn bringup_ssh_key_line(text: &str) -> Result<String, String> {
    use base64::Engine as _;
    const REFUSED: &str = REFUSED_SSH_KEY;
    let text = text.trim();
    let mut parts = text.split_whitespace();
    let kind = parts.next().unwrap_or_default();
    let blob = parts.next().unwrap_or_default();
    if !matches!(
        kind,
        "ssh-ed25519"
            | "ssh-rsa"
            | "ecdsa-sha2-nistp256"
            | "ecdsa-sha2-nistp384"
            | "ecdsa-sha2-nistp521"
    ) {
        return Err(REFUSED.into());
    }
    let wire = base64::engine::general_purpose::STANDARD
        .decode(blob)
        .map_err(|_| REFUSED.to_string())?;
    let named = wire
        .get(..4)
        .and_then(|len| usize::try_from(u32::from_be_bytes(len.try_into().ok()?)).ok())
        .and_then(|len| wire.get(4..4 + len));
    if named != Some(kind.as_bytes()) {
        return Err(REFUSED.into());
    }
    Ok(format!("{kind} {blob}\n"))
}

pub(crate) fn prepare_handoff_root() -> Result<PathBuf, String> {
    let dir = tempfile::Builder::new()
        .prefix("tilo-imager-handoff-")
        .tempdir()
        .map_err(|error| error.to_string())?;
    set_mode(dir.path(), 0o700).map_err(|error| error.to_string())?;
    Ok(dir.keep())
}

fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode))
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
        Ok(())
    }
}

pub fn apply_setup_handoff(
    root: &Path,
    profile: &InstallProfile,
    wifi_psk: &str,
) -> Result<(), String> {
    write_install_purpose(root, profile)?;
    let ssid = profile.wifi_ssid.trim();
    if !ssid.is_empty() {
        write_wifi_connection(root, ssid, wifi_psk)?;
    }
    if profile.enroll_local_identity {
        let label = profile.device_label.trim();
        if label.is_empty() {
            return Err("A device name is required to enroll this machine's identity.".into());
        }
        stage_identity_ticket(root, profile, label)?;
    }
    Ok(())
}

/// Authorize the new device without copying the person's root or certificate.
#[cfg(unix)]
fn stage_identity_ticket(root: &Path, profile: &InstallProfile, label: &str) -> Result<(), String> {
    if profile.user.username.trim().is_empty() {
        return Err("Choose the account name before enrolling this device.".into());
    }
    let authority = tilo_api::daemon::this_computer().map_err(|error| {
        format!("This machine cannot issue the ticket the image joins with: {error}")
    })?;
    let answer = authority
        .act(
            tilo_device_identity::login::ISSUE,
            serde_json::json!({ "label": label, "wait": false }),
        )
        .map_err(|error| format!("The ticket the image joins with was not issued: {error}"))?;
    let ticket = answer
        .get("ticket")
        .and_then(serde_json::Value::as_str)
        .filter(|text| !text.is_empty())
        .ok_or("The ticket the image joins with was not answered")?;
    write_identity_ticket(root, ticket).map_err(|error| error.to_string())
}

// tilo-runtime.service imports this credential before sign-in. The planned
// server installer consumes its own, separate /etc/tilo/ticket on the live OS.
#[cfg(unix)]
fn write_identity_ticket(root: &Path, ticket: &str) -> io::Result<()> {
    let directory = root.join("etc/credstore");
    fs::create_dir_all(&directory)?;
    tilo_files::native::atomic::write_with_mode(
        &directory.join("tilo.ticket"),
        ticket.as_bytes(),
        0o600,
    )
}

/// See the Unix `stage_identity_ticket`: the image's accounts own their files, so only a Unix
/// machine stages one an image's first boot may read.
#[cfg(not(unix))]
fn stage_identity_ticket(
    _root: &Path,
    _profile: &InstallProfile,
    _label: &str,
) -> Result<(), String> {
    Err("This machine cannot give the image a ticket to join with.".into())
}

fn write_install_purpose(root: &Path, profile: &InstallProfile) -> Result<(), String> {
    if !install_profile_model::valid_purpose(&profile.purpose) {
        return Err("Invalid installation purpose.".into());
    }
    let directory = root.join("etc/tilo");
    fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
    fs::write(
        directory.join("install-purpose"),
        format!("{}\n", profile.purpose),
    )
    .map_err(|error| error.to_string())
}

pub fn install_staged_onto_mounted_root(mnt: &Path, staged: &Path) -> io::Result<()> {
    if staged.join(BROUGHT_STAGE).exists() {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "Folders are brought along on an installer drive: write the installer to bring them",
        ));
    }
    let etc = first_existing(&[
        glob_one(mnt, "state/deploy/*/etc")?,
        glob_one(mnt, "ostree/deploy/*/deploy/*/etc")?,
    ])
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "mounted disk has no installed Tilo /etc",
        )
    })?;
    let var = first_existing(&[
        glob_one(mnt, "state/os/*/var")?,
        glob_one(mnt, "ostree/deploy/*/var")?,
    ])
    .ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::NotFound,
            "mounted disk has no installed Tilo /var",
        )
    })?;
    let placed = block_devices::root_customization::Placed::before_copy(staged, &etc, &var)?;
    let staged_etc = staged.join("etc");
    if staged_etc.is_dir() {
        copy_tree(&staged_etc, &etc)?;
    }
    let staged_var = staged.join("var");
    if staged_var.is_dir() {
        refuse_human_root_secret(&staged_var)?;
        copy_tree(&staged_var, &var)?;
    }
    block_devices::root_customization::finish(
        &etc,
        &var,
        staged,
        placed,
        block_devices::root_customization::Requests {
            ssh_key: BRINGUP_SSH_KEY,
            home_files: ACCOUNT_HOME_FILES,
            validate_keys: |keys| validate_bringup_ssh_key(keys).map_err(io::Error::other),
            valid_home_name: home_file_name_is_safe,
        },
    )
}

fn too_big() -> io::Error {
    io::Error::new(
        io::ErrorKind::StorageFull,
        crate::setup::strings::t("imager-transfer-too-big"),
    )
}

fn check_cancelled(cancelled: &dyn Fn() -> bool) -> io::Result<()> {
    if cancelled() {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            crate::setup::strings::t("imager-transfer-cancelled"),
        ));
    }
    Ok(())
}

fn header_offset(device_len: u64) -> io::Result<u64> {
    device_len
        .checked_sub(PROFILE_BLOCK_SIZE as u64 + SETUP_HANDOFF_HEADER_SIZE)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::StorageFull,
                crate::setup::strings::t("imager-transfer-setup-size"),
            )
        })
}

// Use the same boundary and payload reservation for the check and the write.
fn archive_space(image_len: u64, header_at: u64, payload_len: u64) -> io::Result<(u64, u64)> {
    let at = image_len
        .checked_next_multiple_of(BROUGHT_ALIGN)
        .ok_or_else(too_big)?;
    let limit = header_at
        .checked_sub(at)
        .and_then(|room| room.checked_sub(payload_len))
        .and_then(|room| room.checked_sub(BROUGHT_NOTE_ROOM))
        .ok_or_else(too_big)?;
    Ok((at, limit))
}

/// Recheck on the writer thread after setup has been staged, before touching
/// the target. The earlier estimate predates the staged files and folders can grow.
pub(crate) fn check_installer_space(
    image_len: u64,
    device_len: u64,
    staged: &Path,
    cancelled: &dyn Fn() -> bool,
) -> io::Result<()> {
    check_cancelled(cancelled)?;
    if !staged.is_dir() {
        return Err(io::Error::other("The staged setup is missing."));
    }
    let header_at = header_offset(device_len)?;
    let payload_len = pack_setup_handoff(staged)?.len() as u64;
    let dir = staged.join(BROUGHT_STAGE);
    if dir.is_dir() {
        let (_, limit) = archive_space(image_len, header_at, payload_len)?;
        let brought = Brought::read(&dir)?;
        // Closing an empty transfer includes the two end-of-archive blocks.
        let mut empty = tar::Builder::new(Vec::new());
        brought.prefix(&mut empty)?;
        let mut remaining = limit
            .checked_sub(empty.into_inner()?.len() as u64)
            .ok_or_else(too_big)?;
        for (_, size) in brought.sizes(cancelled)? {
            remaining = remaining.checked_sub(size).ok_or_else(too_big)?;
        }
    } else if header_at
        .checked_sub(image_len)
        .is_none_or(|room| room < payload_len)
    {
        return Err(io::Error::new(
            io::ErrorKind::StorageFull,
            crate::setup::strings::t("imager-transfer-setup-size"),
        ));
    }
    check_cancelled(cancelled)
}

pub fn embed_setup_handoff(
    device: &Path,
    image_len: u64,
    device_len: u64,
    staged: &Path,
) -> io::Result<()> {
    let header_at = header_offset(device_len)?;
    let mut file = OpenOptions::new().write(true).open(device)?;
    // The folders brought along go first, right past the image, and the handoff's note says
    // where: the live installer reads them from there straight onto the disk it installs.
    let brought_dir = staged.join(BROUGHT_STAGE);
    if brought_dir.is_dir() {
        let brought = Brought::read(&brought_dir)?;
        let without_note = u64::try_from(pack_setup_handoff(staged)?.len()).unwrap_or(u64::MAX);
        let (at, limit) = archive_space(image_len, header_at, without_note)?;
        let (length, digest) =
            stream_brought(&mut file, at, limit, &brought, brought_owner(staged)?)?;
        let note = staged.join(BROUGHT_NOTE);
        if let Some(parent) = note.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&note, format!("{at} {length} {digest}\n"))?;
        set_mode(&note, 0o644)?;
    }
    let payload = pack_setup_handoff(staged)?;
    let payload_at = header_at
        .checked_sub(u64::try_from(payload.len()).unwrap_or(u64::MAX))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "setup handoff does not fit on the drive",
            )
        })?;
    if payload_at < image_len {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "installer medium has no room between the image and the setup profile",
        ));
    }
    let digest = hex::encode(Sha256::digest(&payload));
    let text = format!("{SETUP_HANDOFF_MAGIC}\n{digest}\n{}\n", payload.len());
    if text.len() > SETUP_HANDOFF_HEADER_SIZE as usize {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "setup handoff header does not fit",
        ));
    }
    let mut header = vec![0_u8; SETUP_HANDOFF_HEADER_SIZE as usize];
    header[..text.len()].copy_from_slice(text.as_bytes());
    file.seek(SeekFrom::Start(payload_at))?;
    file.write_all(&payload)?;
    file.seek(SeekFrom::Start(header_at))?;
    file.write_all(&header)?;
    file.sync_all()?;
    Ok(())
}

fn pack_setup_handoff(staged: &Path) -> io::Result<Vec<u8>> {
    refuse_human_root_secret(&staged.join("var"))?;
    let mut files = Vec::new();
    collect_files(staged, &mut files)?;
    // What is brought along goes as a stream of its own; the stage only names it.
    let brought = staged.join(BROUGHT_STAGE);
    files.retain(|path| !path.starts_with(&brought));
    files.sort();
    let mut payload = Vec::new();
    for path in files {
        let relative = path.strip_prefix(staged).unwrap_or(&path);
        let relative = relative.to_str().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidInput,
                "setup handoff path is not UTF-8",
            )
        })?;
        let bytes = fs::read(&path)?;
        payload.extend_from_slice(relative.as_bytes());
        payload.push(b'\n');
        payload.extend_from_slice(bytes.len().to_string().as_bytes());
        payload.push(b'\n');
        payload.extend_from_slice(&bytes);
    }
    Ok(payload)
}

fn collect_files(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    if !dir.exists() {
        return Ok(());
    }
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        if path.is_dir() {
            collect_files(&path, files)?;
        } else if path.is_file() {
            files.push(path);
        }
    }
    Ok(())
}

fn nm_keyfile_value(value: &str) -> String {
    let rest = value.trim_start_matches(' ');
    let mut escaped = "\\s".repeat(value.len() - rest.len());
    for ch in rest.chars() {
        if ch == '\\' {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

fn write_wifi_connection(root: &Path, ssid: &str, psk: &str) -> Result<(), String> {
    if ssid.is_empty() || ssid.len() > 32 || ssid.bytes().any(|byte| byte < 0x20 || byte == b'"') {
        return Err(
            "Wi-Fi name must be 1–32 characters without quotes or control characters.".into(),
        );
    }
    if !(8..=63).contains(&psk.len())
        || !psk
            .bytes()
            .all(|byte| (0x20..0x7f).contains(&byte) && byte != b'"')
    {
        return Err("Wi-Fi password must be 8–63 printable characters without quotes.".into());
    }
    let dir = root.join("etc/NetworkManager/system-connections");
    fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
    let path = dir.join("tilo-setup.nmconnection");
    let ssid = nm_keyfile_value(ssid);
    let psk = nm_keyfile_value(psk);
    let body = format!(
        "[connection]\nid=tilo-setup\nuuid=3f1c0a6e-7b2d-4e59-9c18-6a4d2b8e0f71\ntype=wifi\nautoconnect=true\nautoconnect-retries=0\n\n[wifi]\nmode=infrastructure\nssid={ssid}\n\n[wifi-security]\nkey-mgmt=wpa-psk\npsk={psk}\n\n[ipv4]\nmethod=auto\n\n[ipv6]\nmethod=auto\n"
    );
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(&path).map_err(|error| error.to_string())?;
    file.write_all(body.as_bytes())
        .map_err(|error| error.to_string())?;
    Ok(())
}

fn glob_one(root: &Path, pattern: &str) -> io::Result<Option<PathBuf>> {
    let mut parts = pattern.split('/');
    let mut current = vec![root.to_path_buf()];
    for part in parts.by_ref() {
        if part == "*" {
            let mut next = Vec::new();
            for dir in &current {
                let Ok(entries) = fs::read_dir(dir) else {
                    continue;
                };
                for entry in entries.flatten() {
                    let path = entry.path();
                    if fs::symlink_metadata(&path).is_ok_and(|meta| meta.is_dir()) {
                        next.push(path);
                    }
                }
            }
            current = next;
        } else {
            current = current
                .into_iter()
                .map(|dir| dir.join(part))
                .filter(|path| fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()))
                .collect();
        }
        if current.is_empty() {
            return Ok(None);
        }
    }
    Ok(current.into_iter().next())
}

fn first_existing(candidates: &[Option<PathBuf>]) -> Option<PathBuf> {
    candidates.iter().find_map(Clone::clone)
}

/// The person's root lives in an identity store, the identity directory's own or an account's
/// below it, whose file provider keeps it in `secrets/`. A joined device gets only the public side
/// of its identity, so a staged home any of whose stores holds secrets is refused whole.
fn refuse_human_root_secret(staged_var: &Path) -> io::Result<()> {
    let Ok(homes) = fs::read_dir(staged_var.join("home")) else {
        return Ok(());
    };
    for home in homes {
        if keeps_secrets(&home?.path().join(".config/tilo/identity"))?.is_some() {
            return Err(io::Error::other(
                "refusing to copy the human root secret onto the target",
            ));
        }
    }
    Ok(())
}

/// The key files the store `store` keeps its identities' secrets in: the `.key` files in its
/// [`secrets_dir`], whatever the store is called.
fn key_files(store: &Path) -> io::Result<Vec<PathBuf>> {
    let mut files: Vec<PathBuf> = match fs::read_dir(secrets_dir(store)) {
        Err(error) if matches!(error.kind(), NotFound | NotADirectory) => return Ok(Vec::new()),
        files => files?
            .map(|file| Ok(file?.path()))
            .collect::<io::Result<_>>()?,
    };
    files.retain(|file| is_secret_file(file));
    Ok(files)
}

/// The store, of `dir` taken as an identity directory, that keeps secrets: one with a key file.
fn keeps_secrets(dir: &Path) -> io::Result<Option<PathBuf>> {
    for store in identity_stores(dir)? {
        if !key_files(&store)?.is_empty() {
            return Ok(Some(store));
        }
    }
    Ok(None)
}

/// Where the key files of the identity directory `identity`'s stores are kept, as files: a
/// hard link to one is the same file, whatever it is called. A store this account cannot read
/// holds no key it could link.
type Keys = std::collections::HashSet<(u64, u64)>;

fn key_inodes(identity: &Path) -> Keys {
    let stores = Some(identity)
        .filter(|dir| dir.is_absolute())
        .map(identity_stores);
    let stores = stores.and_then(Result::ok).unwrap_or_default();
    let files = stores
        .iter()
        .flat_map(|store| key_files(store).unwrap_or_default());
    let metas = files.filter_map(|file| fs::metadata(file).ok());
    metas.filter_map(|meta| inode(&meta)).collect()
}

/// A file's (device, inode), which names it whatever it is called; Unix alone gives it.
#[cfg(unix)]
fn inode(meta: &fs::Metadata) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    Some((meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn inode(_: &fs::Metadata) -> Option<(u64, u64)> {
    None
}

/// Refuse the file at `path` (its metadata `meta`) when it can keep a root: a key file a store
/// names so, wherever it lies; a key file of the person's own store under another name; or a file
/// of the system's secret store (GNOME's keyring, KDE's wallet, the macOS Keychain), which keeps
/// roots under the login password alone.
fn refuse_secret_file(path: &Path, meta: &fs::Metadata, keys: &Keys) -> Result<(), String> {
    let keyring = ["keyring", "kwl", "keychain-db"].map(std::ffi::OsStr::new);
    if path.extension().is_some_and(|kind| keyring.contains(&kind))
        || is_secret_file(path)
        || inode(meta).is_some_and(|inode| keys.contains(&inode))
    {
        return Err(crate::setup::strings::t_args(
            "imager-bring-secret",
            &[("file", arg(path))],
        ));
    }
    Ok(())
}

/// Refuse `dir`, in the brought `folder` or above it, when it is taken as an identity directory
/// with a store that keeps secrets and the folder holds that store or lies in it, or one that
/// cannot be read: the person's root goes onto no other computer, brought along or not.
fn refuse_identity_dir(folder: &Path, dir: &Path) -> Result<(), String> {
    let unread = |error| format!("{} does not read: {error}", dir.display());
    let Some(store) = keeps_secrets(dir).map_err(unread)? else {
        return Ok(());
    };
    let store = fs::canonicalize(&store).unwrap_or(store);
    let real = fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let words = match (store.starts_with(&real), real.starts_with(&store)) {
        (true, _) => "imager-bring-identity",
        (_, true) => "imager-bring-identity-inside",
        _ => return Ok(()),
    };
    let args = [("folder", arg(folder)), ("store", arg(&store))];
    Err(crate::setup::strings::t_args(words, &args))
}

fn arg(path: &Path) -> tilo_ui_base::i18n::ArgValue {
    path.display().to_string().into()
}

/// Refuse the brought `folder` when it lies in an identity directory that keeps secrets
/// ([`refuse_identity_dir`]), as its real path names the folders above it.
fn refuse_identity_above(folder: &Path) -> Result<(), String> {
    let real = fs::canonicalize(folder)
        .map_err(|error| format!("{} does not read: {error}", folder.display()))?;
    real.ancestors()
        .try_for_each(|dir| refuse_identity_dir(folder, dir))
}

fn copy_tree(from: &Path, to: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(from)?.is_dir() {
        return Err(io::Error::other("handoff source is not a real directory"));
    }
    ensure_copy_directory(to, Path::new(""))?;
    for entry in walkdir(from)? {
        let relative = entry.strip_prefix(from).map_err(io::Error::other)?;
        let dest = to.join(relative);
        let meta = fs::symlink_metadata(&entry)?;
        if meta.is_dir() {
            ensure_copy_directory(to, relative)?;
            continue;
        }
        if !meta.is_file() {
            continue;
        }
        if let Some(parent) = relative.parent() {
            ensure_copy_directory(to, parent)?;
        }
        if fs::symlink_metadata(&dest).is_ok_and(|meta| meta.file_type().is_symlink()) {
            fs::remove_file(&dest)?;
        }
        fs::copy(&entry, &dest)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            set_mode(&dest, meta.mode() & 0o777)?;
        }
    }
    Ok(())
}

fn ensure_copy_directory(root: &Path, relative: &Path) -> io::Result<()> {
    let mut current = root.to_path_buf();
    for component in std::iter::once(None).chain(relative.components().map(Some)) {
        if let Some(component) = component {
            let std::path::Component::Normal(name) = component else {
                return Err(io::Error::other(
                    "handoff directory escapes its destination",
                ));
            };
            current.push(name);
        }
        match fs::symlink_metadata(&current) {
            Ok(meta) if meta.is_dir() => {}
            Ok(_) => {
                return Err(io::Error::other(
                    "handoff destination is not a real directory",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => fs::create_dir(&current)?,
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn walkdir(root: &Path) -> io::Result<Vec<PathBuf>> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        out.push(dir.clone());
        for entry in fs::read_dir(&dir)? {
            let path = entry?.path();
            if fs::symlink_metadata(&path)?.is_dir() {
                stack.push(path);
            } else {
                out.push(path);
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod brought_tests {
    use super::*;

    /// A medium's tail as the handoff fills it: the image, room, the handoff and the profile.
    fn medium(dir: &Path, len: u64) -> PathBuf {
        let path = dir.join("medium");
        let file = File::create(&path).unwrap();
        file.set_len(len).unwrap();
        path
    }

    #[test]
    fn a_file_that_shrinks_after_its_header_is_written_fails_the_transfer() {
        struct ShrinkOnWrite(File);
        impl Write for ShrinkOnWrite {
            fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
                self.0.set_len(0)?;
                Ok(bytes.len())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("report");
        let mut file = File::create(&path).unwrap();
        file.write_all(&[1; 800]).unwrap();
        let mut archive = tar::Builder::new(ShrinkOnWrite(file));
        let error =
            append_file(&mut archive, &path, Path::new("report"), None, &Keys::new()).unwrap_err();
        assert!(error.to_string().contains("report"), "{error}");
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_file(&path).unwrap();
        assert!(append_file(&mut archive, &path, Path::new("report"), None, &Keys::new()).is_err());
    }

    #[test]
    fn the_space_check_matches_the_archive_even_with_long_names_and_staged_settings() {
        let source = tempfile::tempdir().unwrap();
        let folder = source.path().join("Documents");
        let nested = folder.join("日".repeat(42));
        fs::create_dir_all(&nested).unwrap();
        fs::write(nested.join("n".repeat(130)), [7; 513]).unwrap();
        let stage = tempfile::tempdir().unwrap();
        stage_brought_folders(stage.path(), "Linux", &"ä".repeat(60), &[folder]).unwrap();
        let settings = stage.path().join("etc/tilo");
        fs::create_dir_all(&settings).unwrap();
        fs::write(settings.join("settings"), [8; 7000]).unwrap();
        let payload = pack_setup_handoff(stage.path()).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let image = BROUGHT_ALIGN + 1;
        let device = medium(drive.path(), 8 << 20);
        embed_setup_handoff(&device, image, 8 << 20, stage.path()).unwrap();
        let note = stage.path().join(BROUGHT_NOTE);
        let text = fs::read_to_string(&note).unwrap();
        let mut fields = text.split_whitespace();
        let start: u64 = fields.next().unwrap().parse().unwrap();
        let bytes: u64 = fields.next().unwrap().parse().unwrap();
        fs::remove_file(note).unwrap();
        let minimum = start
            + bytes
            + BROUGHT_NOTE_ROOM
            + payload.len() as u64
            + SETUP_HANDOFF_HEADER_SIZE
            + PROFILE_BLOCK_SIZE as u64;
        let check = |size| check_installer_space(image, size, stage.path(), &|| false);
        assert_eq!(
            check(minimum - 1).unwrap_err().kind(),
            io::ErrorKind::StorageFull
        );
        check(minimum).unwrap();
        File::options()
            .write(true)
            .open(&device)
            .unwrap()
            .set_len(minimum)
            .unwrap();
        embed_setup_handoff(&device, image, minimum, stage.path()).unwrap();
        assert_eq!(fs::metadata(device).unwrap().len(), minimum);
    }

    #[test]
    fn a_setup_without_folders_still_needs_room_for_its_header_and_payload() {
        let stage = tempfile::tempdir().unwrap();
        fs::write(stage.path().join("setting"), b"value").unwrap();
        let image = 1024;
        let size = image + PROFILE_BLOCK_SIZE as u64 + SETUP_HANDOFF_HEADER_SIZE;
        assert_eq!(
            check_installer_space(image, size, stage.path(), &|| false)
                .unwrap_err()
                .kind(),
            io::ErrorKind::StorageFull
        );
        assert_eq!(
            check_installer_space(image, size, stage.path(), &|| true)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Interrupted
        );
        check_installer_space(image, size + 512, stage.path(), &|| false).unwrap();
    }

    /// Folders brought along go onto the medium as one stream past the image, laid out as their
    /// system keeps them; the handoff's note says where it lies, how long it is and its SHA-256,
    /// and the handoff itself does not carry them. A link among them stays behind.
    #[cfg(unix)]
    #[test]
    fn brought_folders_stream_onto_the_medium_past_the_image() {
        let home = tempfile::tempdir().unwrap();
        let documents = home.path().join("Documents");
        fs::create_dir_all(documents.join("Taxes")).unwrap();
        fs::write(documents.join("Taxes/2025.pdf"), b"%PDF-1.7").unwrap();
        fs::write(documents.join("notes.txt"), b"notes").unwrap();
        std::os::unix::fs::symlink("/etc/passwd", documents.join("passwd")).unwrap();
        let stage = tempfile::tempdir().unwrap();
        stage_brought_folders(stage.path(), "Windows", "Zoë García", &[documents.clone()]).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let image_len = 3 << 20;
        let device_len = 64 << 20;
        let device = medium(drive.path(), device_len);

        embed_setup_handoff(&device, image_len, device_len, stage.path()).unwrap();

        let note = fs::read_to_string(stage.path().join(BROUGHT_NOTE)).unwrap();
        let [at, length, digest] = note.split_whitespace().collect::<Vec<_>>()[..] else {
            panic!("the note is `offset length sha256`: {note:?}");
        };
        let (at, length): (u64, u64) = (at.parse().unwrap(), length.parse().unwrap());
        assert_eq!(
            at, image_len,
            "the stream starts at the first boundary past the image"
        );
        let bytes = fs::read(&device).unwrap();
        let stream = &bytes[usize::try_from(at).unwrap()..usize::try_from(at + length).unwrap()];
        assert_eq!(hex::encode(Sha256::digest(stream)), digest);
        // The room the Imager asks of a drive for them, before it writes, holds what was written.
        let sized: u64 = brought_sizes(&[documents])
            .unwrap()
            .iter()
            .map(|(_, size)| size)
            .sum();
        assert!(
            brought_room(sized) >= length + BROUGHT_NOTE_ROOM,
            "{sized} asked for a stream of {length}"
        );
        let mut archive = tar::Archive::new(stream);
        let mut found = std::collections::BTreeMap::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let path = entry.path().unwrap().display().to_string();
            let mut text = String::new();
            entry.read_to_string(&mut text).unwrap();
            found.insert(path.trim_end_matches('/').to_owned(), text);
        }
        assert_eq!(found["brought-from"], "Windows\n");
        assert_eq!(
            found["Users/Zoë García/Documents/Taxes/2025.pdf"],
            "%PDF-1.7"
        );
        assert_eq!(found["Users/Zoë García/Documents/notes.txt"], "notes");
        assert!(
            !found.contains_key("Users/Zoë García/Documents/passwd"),
            "{found:?}"
        );
        let payload = pack_setup_handoff(stage.path()).unwrap();
        let packed = String::from_utf8_lossy(&payload);
        assert!(packed.contains(BROUGHT_NOTE) && !packed.contains(BROUGHT_STAGE));
    }

    /// A person's root never comes along in a brought folder: a home whose identity directory
    /// keeps secrets, or a folder inside that directory, is refused as it is chosen, saying which
    /// folder holds it; one whose store appeared after it was chosen is refused as the drive is
    /// written, before any secret is on it.
    #[cfg(unix)]
    #[test]
    fn a_folder_holding_an_identity_store_is_not_brought_along() {
        let homes = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(homes.path()).unwrap().join("ada");
        fs::create_dir_all(home.join("Documents")).unwrap();
        fs::write(home.join("Documents/notes.txt"), b"notes").unwrap();
        let identity = home.join(".config/tilo/identity");
        let secrets = identity.join("accounts/1000/secrets");
        fs::create_dir_all(&secrets).unwrap();
        fs::write(secrets.join(KEY), b"the person's root").unwrap();
        std::os::unix::fs::symlink(identity.join("accounts"), home.join("accounts")).unwrap();
        for chosen in [
            home.clone(),
            identity.join("accounts/1000"),
            home.join("accounts/1000"),
        ] {
            let refused = brought_sizes(std::slice::from_ref(&chosen)).unwrap_err();
            assert!(refused.contains(&chosen.display().to_string()), "{refused}");
            assert!(
                refused.contains(&identity.display().to_string()),
                "{refused}"
            );
        }
        assert!(brought_sizes(&[home.join("Documents")]).is_ok());

        let stage = tempfile::tempdir().unwrap();
        stage_brought_folders(stage.path(), "Linux", "ada", &[home]).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let device = medium(drive.path(), 64 << 20);
        let refused = embed_setup_handoff(&device, 3 << 20, 64 << 20, stage.path()).unwrap_err();

        assert!(
            refused
                .to_string()
                .contains(&identity.display().to_string()),
            "{refused}"
        );
        let written = fs::read(&device).unwrap();
        assert!(
            !written
                .windows(17)
                .any(|bytes| bytes == b"the person's root"),
            "the root went onto the drive"
        );
    }

    /// The file a store keeps an identity's secret in, as its locator names it.
    const KEY: &str = "5ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2e75ec2.key";

    /// Ada's home, which `make` fills, is refused as it is chosen and again as the drive is
    /// written, both times in words that name `named` below it, and `secret` stays off the drive.
    #[cfg(unix)]
    fn refused_both_ways(
        make: impl FnOnce(&Path),
        named: &str,
        secret: &[u8],
    ) -> tempfile::TempDir {
        let homes = tempfile::tempdir().unwrap();
        let home = fs::canonicalize(homes.path()).unwrap().join("ada");
        fs::create_dir_all(home.join("Documents")).unwrap();
        fs::write(home.join("Documents/notes.txt"), b"notes").unwrap();
        make(&home);
        let named = home.join(named).display().to_string();

        let refused = brought_sizes(std::slice::from_ref(&home)).unwrap_err();
        assert!(refused.contains(&named), "{refused}");

        let stage = tempfile::tempdir().unwrap();
        stage_brought_folders(stage.path(), "Linux", "ada", &[home]).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let device = medium(drive.path(), 64 << 20);
        let refused = embed_setup_handoff(&device, 3 << 20, 64 << 20, stage.path()).unwrap_err();
        assert!(refused.to_string().contains(&named), "{refused}");
        let written = fs::read(&device).unwrap();
        assert!(
            !written.windows(secret.len()).any(|bytes| bytes == secret),
            "the secret went onto the drive"
        );
        homes
    }

    /// A store is known by what it holds, not where it is kept: a backup copy of the identity
    /// directory, one in the trash and a named profile's store are each refused.
    #[cfg(unix)]
    #[test]
    fn an_identity_store_under_another_name_is_not_brought_along() {
        for (store, named) in [
            (
                ".config/tilo.bak/identity/accounts/1000",
                ".config/tilo.bak/identity/accounts/1000",
            ),
            (
                ".local/share/Trash/files/identity",
                ".local/share/Trash/files/identity",
            ),
            ("profiles/vm/identity", "profiles/vm/identity"),
        ] {
            refused_both_ways(
                |home| {
                    let secrets = home.join(store).join("secrets");
                    fs::create_dir_all(&secrets).unwrap();
                    fs::write(secrets.join(KEY), b"a root kept elsewhere").unwrap();
                },
                named,
                b"a root kept elsewhere",
            );
        }
    }

    /// A key file of the person's own store, hard linked into a brought folder under any name, is
    /// refused: it is the same file.
    #[cfg(unix)]
    #[test]
    fn a_hard_link_to_a_key_file_is_not_brought_along() {
        let config = tempfile::tempdir().unwrap();
        let secrets = config.path().join("tilo/identity/accounts/1000/secrets");
        fs::create_dir_all(&secrets).unwrap();
        fs::write(secrets.join(KEY), b"the linked root").unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set("XDG_CONFIG_HOME", config.path())
            .remove("TILO_RUNTIME_PROFILE");
        refused_both_ways(
            |home| fs::hard_link(secrets.join(KEY), home.join("Documents/notes.bin")).unwrap(),
            "Documents/notes.bin",
            b"the linked root",
        );
    }

    /// The system's secret store keeps roots under the login password alone, so its files do not
    /// come along in a home: GNOME's keyring, KDE's wallet and the macOS Keychain.
    #[cfg(unix)]
    #[test]
    fn the_systems_secret_store_is_not_brought_along() {
        for file in [
            ".local/share/keyrings/login.keyring",
            ".local/share/kwalletd/kdewallet.kwl",
            "Library/Keychains/login.keychain-db",
        ] {
            refused_both_ways(
                |home| {
                    let path = home.join(file);
                    fs::create_dir_all(path.parent().unwrap()).unwrap();
                    fs::write(path, b"the login keyring").unwrap();
                },
                file,
                b"the login keyring",
            );
        }
    }

    /// An identity directory with a store that does not read is refused, whatever it holds:
    /// another account's store that refuses its reader, or one that loops.
    #[cfg(unix)]
    #[test]
    fn an_identity_store_that_does_not_read_is_not_brought_along() {
        use std::os::unix::fs::PermissionsExt;
        let identity = ".config/tilo/identity";
        let homes = refused_both_ways(
            |home| {
                let accounts = home.join(identity).join("accounts");
                fs::create_dir_all(accounts.join("1002/secrets")).unwrap();
                fs::write(accounts.join("1002/secrets/notes"), b"another account").unwrap();
                fs::set_permissions(accounts.join("1002"), fs::Permissions::from_mode(0o000))
                    .unwrap();
                std::os::unix::fs::symlink("1001", accounts.join("1001")).unwrap();
            },
            identity,
            b"another account",
        );
        let home = fs::canonicalize(homes.path()).unwrap().join("ada");
        let refused = brought_sizes(std::slice::from_ref(&home)).unwrap_err();
        assert!(refused.contains("does not read"), "{refused}");
        let accounts = home.join(identity).join("accounts/1002");
        fs::set_permissions(accounts, fs::Permissions::from_mode(0o700)).unwrap();
    }

    /// Files that merely share a store's names (`accounts`, `secrets`) hold no store, even in
    /// Tilo's own identity directory, and a home with them comes along.
    #[test]
    fn files_named_like_a_store_come_along() {
        let homes = tempfile::tempdir().unwrap();
        let home = homes.path().join("ada");
        let identity = home.join(".config/tilo/identity");
        fs::create_dir_all(&identity).unwrap();
        fs::write(identity.join("accounts"), b"ledger").unwrap();
        fs::write(identity.join("secrets"), b"a diary").unwrap();

        brought_sizes(&[home]).unwrap();
    }

    /// A project's own keys in its `secrets` folder are not an identity store's: they come along.
    #[test]
    fn a_projects_own_keys_come_along() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join("Projects");
        let secrets = projects.join("web/secrets");
        fs::create_dir_all(&secrets).unwrap();
        fs::write(secrets.join("server.key"), b"tls").unwrap();

        brought_sizes(&[projects]).unwrap();
    }

    /// A copy of a store's key file, out of any store and under another folder's name, is
    /// refused by its name alone.
    #[cfg(unix)]
    #[test]
    fn a_copied_key_file_is_not_brought_along() {
        let copy = format!("Documents/keys-backup/{KEY}");
        refused_both_ways(
            |home| {
                fs::create_dir_all(home.join("Documents/keys-backup")).unwrap();
                fs::write(home.join(&copy), b"a copied root").unwrap();
            },
            &copy,
            b"a copied root",
        );
    }

    /// Folders that do not fit between the image and the handoff are refused in so many words.
    #[test]
    fn brought_folders_that_do_not_fit_are_refused() {
        let home = tempfile::tempdir().unwrap();
        let big = home.path().join("Videos");
        fs::create_dir_all(&big).unwrap();
        fs::write(big.join("film.mkv"), vec![7_u8; 5 << 20]).unwrap();
        let stage = tempfile::tempdir().unwrap();
        stage_brought_folders(stage.path(), "macOS", "ada", &[big]).unwrap();
        let drive = tempfile::tempdir().unwrap();
        let device_len = 6 << 20;
        let device = medium(drive.path(), device_len);

        let refused = embed_setup_handoff(&device, 2 << 20, device_len, stage.path()).unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::StorageFull);
        assert!(!stage.path().join(BROUGHT_NOTE).exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_link_cannot_take_the_place_of_the_chosen_folder() {
        let home = tempfile::tempdir().unwrap();
        let selected = home.path().join("Projects");
        let moved = home.path().join("Archive");
        fs::create_dir(&selected).unwrap();
        let stage = tempfile::tempdir().unwrap();
        let folders = std::slice::from_ref(&selected);
        stage_brought_folders(stage.path(), "Linux", "李 明", folders).unwrap();
        fs::rename(&selected, &moved).unwrap();
        std::os::unix::fs::symlink(&moved, &selected).unwrap();
        assert!(brought_sizes(folders).is_err());
        let device = medium(home.path(), 64 << 20);
        assert!(embed_setup_handoff(&device, 3 << 20, 64 << 20, stage.path()).is_err());
        assert!(!stage.path().join(BROUGHT_NOTE).exists());
    }

    /// Only a folder under a plain name is staged, once, from a system Tilo brings folders from.
    #[test]
    fn only_plain_folders_are_staged() {
        let home = tempfile::tempdir().unwrap();
        let one = home.path().join("a/Photos");
        let two = home.path().join("b/Photos");
        fs::create_dir_all(&one).unwrap();
        fs::create_dir_all(&two).unwrap();
        let stage = tempfile::tempdir().unwrap();
        for person in [
            "",
            ".hidden",
            "..",
            "A/B",
            "A\\B",
            "C:drive",
            "name\nother",
            "name ",
        ] {
            assert!(
                stage_brought_folders(stage.path(), "Windows", person, std::slice::from_ref(&one))
                    .is_err()
            );
        }
        let twice =
            stage_brought_folders(stage.path(), "Linux", "ada", &[one.clone(), two]).unwrap_err();
        assert!(twice.contains("Two folders are called Photos"), "{twice}");
        let elsewhere = stage_brought_folders(stage.path(), "BeOS", "ada", &[one]).unwrap_err();
        assert!(elsewhere.contains("BeOS"), "{elsewhere}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An image written with no enrolment carries no identity to join with.
    #[test]
    fn an_image_written_without_adding_a_device_carries_no_ticket() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("image");
        fs::create_dir(&root).unwrap();
        let profile = InstallProfile {
            wifi_ssid: "Home".into(),
            ..InstallProfile::default()
        };
        apply_setup_handoff(&root, &profile, "hunter22").unwrap();
        assert!(!root.join("etc/credstore/tilo.ticket").exists());
        assert!(!root.join("etc/tilo/ticket").exists());
    }

    #[cfg(unix)]
    #[test]
    fn both_install_routes_deliver_the_daemon_credential() {
        use std::os::unix::fs::PermissionsExt;

        let stage = tempfile::tempdir().unwrap();
        write_identity_ticket(stage.path(), "one-use").unwrap();
        assert_eq!(
            pack_setup_handoff(stage.path()).unwrap(),
            b"etc/credstore/tilo.ticket\n7\none-use"
        );

        let disk = tempfile::tempdir().unwrap();
        let etc = disk.path().join("state/deploy/first/etc");
        fs::create_dir_all(&etc).unwrap();
        fs::create_dir_all(disk.path().join("state/os/first/var")).unwrap();
        install_staged_onto_mounted_root(disk.path(), stage.path()).unwrap();
        let credential = etc.join("credstore/tilo.ticket");
        assert_eq!(fs::read(&credential).unwrap(), b"one-use");
        assert_eq!(
            fs::metadata(credential).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }

    /// A machine that asks for the image to come up joined gets a ticket, never a certificate or
    /// a root: with no daemon to issue one here, it is told so and the image carries nothing.
    #[cfg(unix)]
    #[test]
    fn refused_join_leaves_no_ticket_or_identity() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("image");
        fs::create_dir(&root).unwrap();
        let profile = InstallProfile {
            enroll_local_identity: true,
            device_label: "Box".into(),
            user: install_profile_model::media::UserAccount {
                username: "ada".into(),
                ..install_profile_model::media::UserAccount::default()
            },
            ..InstallProfile::default()
        };
        // No daemon serves this test: nothing is written, and the person is told why.
        let refused = apply_setup_handoff(&root, &profile, "").unwrap_err();
        assert!(refused.contains("ticket"), "{refused}");
        assert!(!root.join("etc/credstore/tilo.ticket").exists());
        assert!(!root.join("etc/tilo/ticket").exists());
        assert!(
            !root.join("var/lib/tilo").exists(),
            "no identity is written"
        );
    }

    /// A person's root kept in their identity store, whether the store is an account's own
    /// (`accounts/<uid>`) or the identity directory a computer kept it in before, never goes onto
    /// the disk the handoff installs onto, nor onto the installer drive.
    #[cfg(unix)]
    #[test]
    fn a_root_in_any_identity_store_stays_off_the_target() {
        for store in ["accounts/1000", ""] {
            let dir = tempfile::tempdir().unwrap();
            let staged = dir.path().join("staged");
            let identity = staged
                .join("var/home/you/.config/tilo/identity")
                .join(store);
            fs::create_dir_all(identity.join("secrets")).unwrap();
            let key = format!("secrets/{}.key", "ab".repeat(32));
            fs::write(identity.join(key), b"root").unwrap();
            let mnt = dir.path().join("mnt");
            fs::create_dir_all(mnt.join("state/deploy/a/etc")).unwrap();
            fs::create_dir_all(mnt.join("state/os/a/var")).unwrap();

            let refused = install_staged_onto_mounted_root(&mnt, &staged).unwrap_err();

            assert!(
                refused.to_string().contains("human root secret"),
                "{store}: {refused}"
            );
            assert!(
                !mnt.join("state/os/a/var/home/you/.config").exists(),
                "{store}: the root was copied onto the target"
            );
            let device = dir.path().join("medium");
            File::create(&device).unwrap().set_len(64 << 20).unwrap();
            let refused = embed_setup_handoff(&device, 1 << 20, 64 << 20, &staged).unwrap_err();
            assert!(
                refused.to_string().contains("human root secret"),
                "{store}: {refused}"
            );
        }
    }
}
