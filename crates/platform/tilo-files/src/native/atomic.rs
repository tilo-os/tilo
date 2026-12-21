//! Replacing a file's contents without a window in which a crash loses them: the write
//! path of [`Dir::write_atomic`](crate::Dir::write_atomic) on Linux and macOS, and the
//! path-based API for native code whose files are a contract with other programs.
//! Writing a temp file and renaming it over the target is not enough: `rename(2)` is
//! atomic only as to the directory entry, so without syncing the temp file and its
//! directory a power loss can leave the entry pointing at blocks that were never
//! written. On Unix a sibling is written, flushed and renamed, then the containing
//! directory is flushed; on admitted local NTFS a write-through sibling is created,
//! flushed, renamed through the held parent, and the retained handle flushed again. It
//! does not create the parent directory: callers know whether a missing parent is a
//! first launch or a bug. The temp file is always beside the target, never in `/tmp`,
//! so the rename stays within one filesystem, and each write gets its own name (process
//! id plus a sequence), so concurrent writers never share one and a crash's leftovers
//! never block the next save.

#[cfg(any(target_os = "macos", target_os = "linux"))]
pub mod bounded;

#[cfg(feature = "json")]
pub mod json;

#[cfg(unix)]
mod existing;
pub mod lease;
#[cfg(unix)]
pub use existing::ExistingCommitError;

#[cfg(unix)]
mod provision;
#[cfg(unix)]
pub use provision::{
    DirectoryReconcileError, DirectoryState, ProvisionError, directory_state, provision_directory,
    reconcile_directory,
};

#[cfg(any(unix, windows))]
mod directory;
#[cfg(any(unix, windows))]
mod identity;
#[cfg(any(unix, windows))]
mod native;
#[cfg(not(any(unix, windows)))]
mod portable;
#[cfg(any(unix, windows))]
mod publication;
#[cfg(any(unix, windows))]
mod replacement_block;
#[cfg(all(any(unix, windows), feature = "test-support"))]
pub mod test_support;
#[cfg(any(unix, windows))]
pub use replacement_block::block_replacement;

/// Where the standard library has no file system (a browser page) there is no file to hold back, so the
/// replacement cannot be blocked.
#[cfg(not(any(unix, windows)))]
pub fn block_replacement(
    _path: &std::path::Path,
    _release: std::sync::mpsc::Receiver<()>,
    _timeout: std::time::Duration,
) -> std::io::Result<std::thread::JoinHandle<()>> {
    Err(std::io::Error::new(
        std::io::ErrorKind::Unsupported,
        "this target has no file system to block a replacement on",
    ))
}

#[cfg(any(unix, windows))]
pub use directory::StorageDirectory;
#[cfg(any(unix, windows))]
pub use identity::{FileIdentity, VolumeIdentity};
#[cfg(any(unix, windows))]
pub use publication::{
    Privacy, PublicationError, PublicationState, PublishMode, append, append_to, appended_durably,
    publication_state, publish_if_absent, replace,
};

#[cfg(any(unix, windows))]
impl From<PublicationError> for io::Error {
    fn from(error: PublicationError) -> Self {
        error.into_io_error()
    }
}

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Sequence for the hidden sibling names [`write_with_temp_opener`] and [`create_with_temp_opener`]
/// offer to caller-supplied temp openers.
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

/// Replaces `path`'s contents durably: a crash at any point leaves either the previous contents or the
/// new ones, and on success the file has exactly `bytes`. The parent directory must already be durable;
/// see [`write_creating_parent`].
pub fn write(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(any(unix, windows))]
    {
        replace(path, bytes, Privacy::Inherit).map_err(PublicationError::into_io_error)
    }
    #[cfg(not(any(unix, windows)))]
    {
        portable::write(path, bytes)
    }
}

/// Saves a user document, following an existing symbolic link and keeping the target's Unix permission
/// bits, where the other [`write()`] consumers replace the directory entry. Existing targets must be
/// writable regular files: a dangling link or a Unix multiply-linked file fails closed rather than
/// detaching another name from the document. Callers must control the containing directory, and this
/// keeps permission bits, not ACLs, ownership or other inode metadata.
pub fn write_preserving_target(path: &Path, bytes: &[u8]) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return write(path, bytes),
        Err(error) => return Err(error),
        Ok(_) => {}
    }
    let target = fs::canonicalize(path)?;
    let metadata = fs::metadata(&target)?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "document target is not a regular file",
        ));
    }
    if metadata.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "document target is read-only",
        ));
    }
    // Directory replacement must not bypass the target's write access; opening without truncating
    // leaves it unchanged on a refusal.
    fs::OpenOptions::new().write(true).open(&target)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "atomic document save cannot preserve multiple hard links",
            ));
        }
        #[cfg(target_os = "linux")]
        {
            publication::save_with_mode(&target, bytes, metadata.permissions().mode() & 0o7777)
                .map_err(PublicationError::into_io_error)
        }
        #[cfg(not(target_os = "linux"))]
        write_with_mode(&target, bytes, metadata.permissions().mode() & 0o7777)
    }
    #[cfg(not(unix))]
    write(&target, bytes)
}

/// [`write()`], creating the parent directory first when it is missing. On Unix the missing part of the
/// chain is created under the deepest existing directory, which is fsynced along with every directory
/// created below it, and the file is published relative to the deepest one; unresolved
/// `missing/../other` suffixes fail before creation. Windows parent creation stays transitional.
pub fn write_creating_parent(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        write_provisioned(path, bytes, Privacy::Inherit, None)
    }
    #[cfg(windows)]
    {
        create_parent(path)?;
        write(path, bytes)
    }
    #[cfg(not(any(unix, windows)))]
    {
        portable::write_creating_parent(path, bytes)
    }
}

/// [`write_with_mode`], creating the parent directory first when it is missing; the final file gets its
/// restrictive mode before its contents are visible.
pub fn write_creating_parent_with_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    #[cfg(windows)]
    publication::validate_windows_mode(mode).map_err(PublicationError::into_io_error)?;
    #[cfg(unix)]
    {
        write_provisioned(path, bytes, Privacy::Inherit, Some(mode))
    }
    #[cfg(windows)]
    {
        create_parent(path)?;
        publication::replace_with_mode(path, bytes, mode).map_err(PublicationError::into_io_error)
    }
    #[cfg(not(any(unix, windows)))]
    {
        portable::write_creating_parent_with_mode(path, bytes, mode)
    }
}

/// [`write_creating_parent`] keeping an existing target's own Unix permission bits, for generated
/// files whose mode is part of them, such as a script's executable bit. A new file gets `0644`; on
/// targets without Unix modes this is [`write_creating_parent`].
pub fn write_creating_parent_preserving_mode(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode =
            fs::metadata(path).map_or(0o644, |metadata| metadata.permissions().mode() & 0o7777);
        write_creating_parent_with_mode(path, bytes, mode)
    }
    #[cfg(not(unix))]
    {
        write_creating_parent(path, bytes)
    }
}

/// Saves user-private state: the parent directory is created owner-only (`0700`) and tightened to
/// `0700` when it already exists, and so is the file. On Unix newly created parent directories are
/// fsynced together with their deepest existing ancestor before the file is published.
pub fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    #[cfg(unix)]
    {
        if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) {
            if let Ok(metadata) = fs::metadata(dir)
                && metadata.is_dir()
                && crate::native::private::owned_by_me(&metadata)
            {
                crate::native::private::restrict_directory(dir)?;
            }
            return write_provisioned(path, bytes, Privacy::OwnerOnly, Some(0o600));
        }
        write_with_mode(path, bytes, 0o600)
    }
    #[cfg(not(unix))]
    {
        create_private_parent(path)?;
        write_with_mode(path, bytes, 0o600)
    }
}

/// `create_dir_all`'s mode only reaches newly created components, so an existing parent is restricted
/// here.
#[cfg(not(unix))]
fn create_private_parent(path: &Path) -> io::Result<()> {
    let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
        return Ok(());
    };
    create_private_directory(dir)
}

/// Creates and restricts a host-owned private directory before locks or watches are opened in it: Unix
/// directories have mode `0700`, an existing one too.
pub fn create_private_directory(dir: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700))
    }
    #[cfg(not(unix))]
    fs::create_dir_all(dir)
}

/// [`write()`], with the temp file opened by `open_temp` instead of this module, for callers that must
/// validate the opened object before writing into it.
pub fn write_with_temp_opener(
    path: &Path,
    bytes: &[u8],
    open_temp: impl FnMut(&Path) -> io::Result<File>,
) -> io::Result<()> {
    publish(path, bytes, open_temp, Publish::Replace).map(|_| ())
}

/// [`write_with_temp_opener`] for contents produced while they are written rather than held in
/// memory: `fill` writes the temp file, which is flushed, renamed into place and its directory
/// synced like any other [`write()`].
pub fn write_streaming(
    path: &Path,
    write_into: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let opened = |tmp: &Path| {
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(tmp)
    };
    publish_with(path, opened, Publish::Replace, write_into).map(|_| ())
}

/// Publishes `bytes` only if nothing exists there yet, never replacing a concurrently created file: the
/// complete, synced temp file is moved or linked into place only while the name is free, and `false`
/// comes back when another writer owns the name.
pub fn create_with_temp_opener(
    path: &Path,
    bytes: &[u8],
    open_temp: impl FnMut(&Path) -> io::Result<File>,
) -> io::Result<bool> {
    publish(path, bytes, open_temp, Publish::CreateNew)
}

/// [`create_with_temp_opener`] for owner-only state: the temp file is created with mode `0600` and
/// the name is published only while it is still absent. A taken name is an `AlreadyExists` error,
/// so a caller that must not overwrite someone else's file fails closed.
pub fn create_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    create_private_streaming(path, |file| file.write_all(bytes))
}

/// Stream a new owner-only file into place. An interrupted write leaves no partial destination.
///
/// # Errors
/// Returns the writer's error, a filesystem error, or `AlreadyExists` if another writer took
/// the name before publication.
pub fn create_private_streaming(
    path: &Path,
    write_into: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<()> {
    let opened = |tmp: &Path| {
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        options.open(tmp)
    };
    if publish_with(path, opened, Publish::CreateNew, write_into)? {
        return Ok(());
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "the file exists already",
    ))
}

#[cfg(unix)]
fn write_provisioned(
    path: &Path,
    bytes: &[u8],
    privacy: Privacy,
    exact_mode: Option<u32>,
) -> io::Result<()> {
    let not_published =
        |source| PublicationError::new(PublicationState::NotPublished, source).into_io_error();
    let name = path.file_name().ok_or_else(|| {
        not_published(io::Error::new(
            io::ErrorKind::InvalidInput,
            "publication path has no file name",
        ))
    })?;
    native::validate_component(name).map_err(not_published)?;
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let directory = provision_directory(parent, privacy).map_err(ProvisionError::into_io_error)?;
    directory
        .publish_with_mode(name, bytes, PublishMode::Replace, privacy, exact_mode)
        .map_err(PublicationError::into_io_error)
}

#[cfg(windows)]
// Ancestor durability is handled elsewhere: `create_dir_all` does not establish that the new parent's
// entry is durable.
fn create_parent(path: &Path) -> io::Result<()> {
    if let Some(dir) = path.parent()
        && !dir.as_os_str().is_empty()
    {
        fs::create_dir_all(dir)?;
    }
    Ok(())
}

/// [`write()`], with Unix permission bits applied to the temp file before it is renamed into place, so
/// the file is never visible with the wrong mode.
pub fn write_with_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    #[cfg(any(unix, windows))]
    {
        publication::replace_with_mode(path, bytes, mode).map_err(PublicationError::into_io_error)
    }
    #[cfg(not(any(unix, windows)))]
    {
        portable::write_with_mode(path, bytes, mode)
    }
}

/// Replaces `path` for data that can be recreated, such as a cache entry: readers still see either the
/// old file or the new one.
pub fn write_regenerable(path: &Path, bytes: &[u8]) -> io::Result<()> {
    publish(
        path,
        bytes,
        |tmp| {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(tmp)
        },
        Publish::ReplaceUnsynced,
    )
    .map(|_| ())
}

/// [`write_regenerable()`] for a private runtime file: the new contents are created with `mode` (less
/// the umask) before they are named.
pub fn write_regenerable_with_mode(path: &Path, bytes: &[u8], mode: u32) -> io::Result<()> {
    publish(
        path,
        bytes,
        |tmp| {
            let mut options = fs::OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, mode);
            #[cfg(not(unix))]
            let _ = mode;
            options.open(tmp)
        },
        Publish::ReplaceUnsynced,
    )
    .map(|_| ())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Publish {
    Replace,
    /// Put into place only while `path` is still absent.
    CreateNew,
    /// Rename over `path` without syncing the file or its directory.
    ReplaceUnsynced,
}

pub(super) fn publish(
    path: &Path,
    bytes: &[u8],
    open: impl FnMut(&Path) -> io::Result<File>,
    how: Publish,
) -> io::Result<bool> {
    publish_with(path, open, how, |file| file.write_all(bytes))
}

pub(super) fn publish_with(
    path: &Path,
    open: impl FnMut(&Path) -> io::Result<File>,
    how: Publish,
    write_into: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<bool> {
    let (tmp, file) = create_temp(path, open)?;
    let sync = how != Publish::ReplaceUnsynced;
    // Closed at the end of the block, before the rename.
    let written = {
        let mut file = file;
        write_into(&mut file).and_then(|()| if sync { file.sync_all() } else { Ok(()) })
    };
    if let Err(error) = written {
        let _ = fs::remove_file(&tmp);
        return Err(error);
    }

    let published = match how {
        Publish::Replace | Publish::ReplaceUnsynced => fs::rename(&tmp, path),
        // Renamed without replacing where the system can, else linked and unlinked: either way
        // only while nothing has the name.
        Publish::CreateNew => crate::native::rename_file_noreplace(&tmp, path).map(drop),
    };
    if how == Publish::CreateNew || published.is_err() {
        // Never leave litter beside the target: after a hard link the temp name is a second link, and
        // after a failed rename it is orphaned; after a rename it is gone already.
        let _ = fs::remove_file(&tmp);
    }
    if let Err(error) = published {
        if how == Publish::CreateNew && error.kind() == io::ErrorKind::AlreadyExists {
            return Ok(false);
        }
        return Err(error);
    }

    // The data is durable before the rename, but the new directory entry is not until its containing
    // directory is synced; report a failing sync.
    if sync {
        sync_directory(parent_or_current(path))?;
    }
    Ok(true)
}

fn parent_or_current(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Whether `name` is one of the temporary siblings this module publishes through: a caller that
/// lists a directory uses it so a crash's leftover is not taken for content.
#[must_use]
pub fn is_temporary_name(name: &std::ffi::OsStr) -> bool {
    let Some(rest) = name
        .to_str()
        .and_then(|name| name.strip_prefix('.'))
        .and_then(|name| name.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = rest.rsplit('.');
    let (Some(sequence), Some(pid), Some(original)) = (parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    !original.is_empty()
        && !sequence.is_empty()
        && sequence.bytes().all(|byte| byte.is_ascii_digit())
        && !pid.is_empty()
        && pid.bytes().all(|byte| byte.is_ascii_digit())
}

/// Flushes an existing directory after publishing or renaming a file inside it. Windows needs a
/// writable directory handle with backup semantics for `FlushFileBuffers`: `File::open` fails before
/// the flush.
pub fn sync_directory(path: &Path) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        options.write(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS);
    }
    let directory = options.open(path)?;
    if !directory.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "expected a directory",
        ));
    }
    directory.sync_all()
}

/// Beside the target so the rename never crosses a filesystem boundary, dot-prefixed so a listing does
/// not take it for content, and suffixed with the process id so two processes writing the same file do
/// not clobber each other's temp file.
fn temp_path(path: &Path, sequence: u64) -> PathBuf {
    let name = path
        .file_name()
        .map_or_else(|| "file".to_string(), |n| n.to_string_lossy().into_owned());
    let tmp_name = format!(".{name}.{}.{sequence}.tmp", std::process::id());
    match path.parent() {
        Some(d) if !d.as_os_str().is_empty() => d.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    }
}

fn create_temp(
    path: &Path,
    mut open: impl FnMut(&Path) -> io::Result<File>,
) -> io::Result<(PathBuf, File)> {
    for _ in 0..32 {
        let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
        let tmp = temp_path(path, sequence);
        match open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "could not allocate a unique atomic-write temporary file",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    use tempfile::TempDir;

    #[test]
    fn a_stream_cannot_replace_a_competing_writer_or_publish_a_partial_file() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("report");
        let interrupted = create_private_streaming(&path, |file| {
            file.write_all(b"partial")?;
            Err(io::ErrorKind::Interrupted.into())
        });
        assert_eq!(interrupted.unwrap_err().kind(), io::ErrorKind::Interrupted);
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);

        let lost = create_private_streaming(&path, |file| {
            file.write_all(b"migration")?;
            fs::write(&path, b"mine")
        });
        assert_eq!(lost.unwrap_err().kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&path).unwrap(), b"mine");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn private_writes_apply_owner_only_modes_before_publication() {
        {
            use std::os::unix::fs::PermissionsExt;

            let d = TempDir::new().unwrap();
            let p = d.path().join("deep").join("vault");
            write_creating_parent_with_mode(&p, b"secret", 0o600).unwrap();
            assert_eq!(
                fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        {
            use std::os::unix::fs::PermissionsExt;
            let d = TempDir::new().unwrap();
            let p = d.path().join("vault.key");
            write_with_mode(&p, b"secret", 0o600).unwrap();
            let mode = fs::metadata(&p).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "a secret must land owner-only");
            assert_eq!(fs::read(&p).unwrap(), b"secret");
        }
        {
            use std::os::unix::fs::PermissionsExt;
            let d = TempDir::new().unwrap();
            let parent = d.path().join("state");
            let p = parent.join("consents.json");
            write_private(&p, b"{}").unwrap();
            let mode = |path: &Path| fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(&parent), 0o700);
            assert_eq!(mode(&p), 0o600);

            fs::set_permissions(&parent, fs::Permissions::from_mode(0o755)).unwrap();
            write_private(&p, b"{\"a\":1}").unwrap();
            assert_eq!(mode(&parent), 0o700, "an existing parent is restricted too");
            assert_eq!(fs::read(&p).unwrap(), b"{\"a\":1}");
        }
    }

    #[test]
    fn streamed_and_private_first_writes_publish_or_refuse() {
        let d = TempDir::new().unwrap();
        let streamed = d.path().join("streamed.bin");
        let mut stamp = None;
        write_streaming(&streamed, |file| {
            file.write_all(b"streamed ")?;
            file.write_all(b"whole")?;
            stamp = Some(file.metadata()?.len());
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&streamed).unwrap(), b"streamed whole");
        assert_eq!(stamp, Some(14), "the fill closure sees the temp file");

        let private = d.path().join("key");
        create_private(&private, b"first").unwrap();
        let refused = create_private(&private, b"second").unwrap_err();
        assert_eq!(refused.kind(), io::ErrorKind::AlreadyExists);
        assert_eq!(fs::read(&private).unwrap(), b"first");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&private).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }
        assert!(
            fs::read_dir(d.path()).unwrap().all(|entry| !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .ends_with(".tmp")),
            "no temporary file is left behind"
        );
    }

    tilo_test_env::scenario! {
        fn atomic_writes_publish_whole_values_beside_their_target;
        phase directory_barriers_target_the_containing_directory;
        {
            {
                assert_eq!(parent_or_current(Path::new("/a/b/c")), Path::new("/a/b"));
                assert_eq!(parent_or_current(Path::new("c")), Path::new("."));
                assert_eq!(parent_or_current(Path::new("/")), Path::new("."));
            }
            {
                let root = tempfile::tempdir().unwrap();
                let file = root.path().join("saved.txt");
                fs::write(&file, b"saved").unwrap();
                sync_directory(root.path()).unwrap();
                assert!(sync_directory(&file).is_err());
                assert!(sync_directory(&root.path().join("missing")).is_err());
            }
        }

        phase writes_publish_only_complete_values_and_leave_no_temporary_files;
        {
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("a.json");
                write(&p, b"hello").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"hello");
            }
            {
                // Not a truncate-in-place: a shorter write must not leave a tail of the previous contents
                // behind.
                let d = TempDir::new().unwrap();
                let p = d.path().join("a.json");
                write(&p, b"a very long previous document").unwrap();
                write(&p, b"short").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"short");
            }
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("a.idx");
                write_regenerable(&p, b"a very long previous entry").unwrap();
                write_regenerable(&p, b"short").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"short");
                assert_eq!(
                    fs::read_dir(d.path()).unwrap().count(),
                    1,
                    "no temp file left"
                );
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt as _;
                let d = TempDir::new().unwrap();
                let p = d.path().join("workspace-id");
                write_regenerable_with_mode(&p, b"workspace-a", 0o600).unwrap();
                write_regenerable_with_mode(&p, b"workspace", 0o600).unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"workspace");
                assert_eq!(
                    fs::metadata(&p).unwrap().permissions().mode() & 0o777,
                    0o600
                );
                assert_eq!(
                    fs::read_dir(d.path()).unwrap().count(),
                    1,
                    "no temp file left"
                );
            }
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("a.json");
                write(&p, b"seed").unwrap();
                write(&p, b"").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"");
            }
            {
                let d = TempDir::new().unwrap();
                write(&d.path().join("a.json"), b"x").unwrap();
                let left: Vec<String> = fs::read_dir(d.path())
                    .unwrap()
                    .filter_map(std::result::Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .filter(|n| Path::new(n).extension().is_some_and(|e| e == "tmp"))
                    .collect();
                assert!(left.is_empty(), "left {left:?}");
            }
            {
                // A fixed `path.tmp` name opened with `create_new` would fail forever after one crash; a
                // truncating open would share it between writers.
                let d = TempDir::new().unwrap();
                let p = d.path().join("state.json");
                for sequence in 0..4 {
                    fs::write(temp_path(&p, sequence), b"left by a crash").unwrap();
                }
                write(&p, b"saved").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"saved");
            }
            {
                use std::sync::{Arc, Barrier};

                let d = TempDir::new().unwrap();
                let target = Arc::new(d.path().join("state"));
                let barrier = Arc::new(Barrier::new(8));
                let mut threads = Vec::new();
                for byte in 0_u8..8 {
                    let target = Arc::clone(&target);
                    let barrier = Arc::clone(&barrier);
                    threads.push(std::thread::spawn(move || {
                        let payload = vec![byte; 64 * 1024];
                        barrier.wait();
                        write(&target, &payload).unwrap();
                    }));
                }
                for thread in threads {
                    thread.join().unwrap();
                }
                let final_value = fs::read(&*target).unwrap();
                assert_eq!(final_value.len(), 64 * 1024);
                assert!(final_value.iter().all(|byte| *byte == final_value[0]));
            }
            {
                let d = TempDir::new().unwrap();
                let target = d.path().join("target");
                fs::create_dir(&target).unwrap();
                fs::write(target.join("marker"), b"original").unwrap();

                let error = write(&target, b"replacement").unwrap_err();
                #[cfg(windows)]
                assert_eq!(
                    publication_state(&error),
                    Some(PublicationState::PublicationUnknown)
                );
                #[cfg(not(windows))]
                let _ = error;
                assert_eq!(fs::read(target.join("marker")).unwrap(), b"original");
                let leftovers = fs::read_dir(d.path())
                    .unwrap()
                    .filter_map(Result::ok)
                    .filter(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                    .count();
                #[cfg(not(windows))]
                assert_eq!(leftovers, 0, "failed rename must remove its temporary file");
                #[cfg(windows)]
                {
                    assert_eq!(leftovers, 1, "ambiguous rename must preserve its stage");
                    let stage = fs::read_dir(d.path())
                        .unwrap()
                        .map(Result::unwrap)
                        .find(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"))
                        .unwrap();
                    assert_eq!(fs::read(stage.path()).unwrap(), b"replacement");
                    let typed = error
                        .into_inner()
                        .unwrap()
                        .downcast::<PublicationError>()
                        .unwrap();
                    assert_eq!(
                        typed.retry_commit().unwrap_err().state(),
                        PublicationState::PublicationUnknown
                    );
                }
            }
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("nope").join("a.json");
                assert!(write(&p, b"x").is_err(), "must not pretend to have written");
                assert!(!p.exists());
            }
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("deep").join("er").join("a.json");
                write_creating_parent(&p, b"x").unwrap();
                assert_eq!(fs::read(&p).unwrap(), b"x");
            }
        }

        phase custom_temp_openers_retry_taken_names_and_never_clobber;
        {
            fn a_custom_opener_sees_hidden_sibling_names_and_retries_taken_ones() {
                let d = TempDir::new().unwrap();
                let p = d.path().join("identity");
                let mut offered = Vec::new();
                write_with_temp_opener(&p, b"bytes", |tmp| {
                    offered.push(tmp.to_path_buf());
                    if offered.len() == 1 {
                        return Err(io::Error::from(io::ErrorKind::AlreadyExists));
                    }
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(tmp)
                })
                .unwrap();
                assert_eq!(offered.len(), 2);
                assert_ne!(offered[0], offered[1]);
                assert!(offered.iter().all(|tmp| tmp.parent() == Some(d.path())));
                assert_eq!(fs::read(&p).unwrap(), b"bytes");
                assert_eq!(fs::read_dir(d.path()).unwrap().count(), 1);
            }
            a_custom_opener_sees_hidden_sibling_names_and_retries_taken_ones();
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("identity");
                fs::write(&p, b"original").unwrap();
                let error = write_with_temp_opener(&p, b"replacement", |_| {
                    Err(io::Error::from(io::ErrorKind::PermissionDenied))
                })
                .unwrap_err();
                assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(fs::read(&p).unwrap(), b"original");
            }
            {
                let d = TempDir::new().unwrap();
                let p = d.path().join("broker-identity");
                let open = |tmp: &Path| {
                    std::fs::OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(tmp)
                };
                assert!(create_with_temp_opener(&p, b"first", open).unwrap());
                assert!(!create_with_temp_opener(&p, b"second", open).unwrap());
                assert_eq!(fs::read(&p).unwrap(), b"first");
                assert_eq!(
                    fs::read_dir(d.path()).unwrap().count(),
                    1,
                    "neither the winner's nor the loser's temp file may remain"
                );
            }
        }
    }

    #[cfg(all(any(unix, windows), feature = "test-support"))]
    #[test]
    fn publication_commit_failure_can_be_retried_without_republishing() {
        use crate::native::atomic::test_support::{Checkpoint, with_failure};
        use crate::native::atomic::{Privacy, PublicationState};

        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("state");
        crate::native::atomic::write(&path, b"old").unwrap();
        let error = with_failure(Checkpoint::BeforeCommit, || {
            crate::native::atomic::replace(&path, b"new", Privacy::Inherit)
        })
        .unwrap_err();
        assert_eq!(error.state(), PublicationState::PublishedDurabilityUnknown);
        assert_eq!(std::fs::read(&path).unwrap(), b"new");
        assert!(error.retry_commit().is_ok());
    }
}

#[cfg(test)]
mod document_target_tests {
    use super::*;
    #[cfg(unix)]
    use std::path::PathBuf;

    #[test]
    fn document_save_readonly_target_refuses_without_changing_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("document");
        fs::write(&path, b"original").unwrap();
        let original = fs::metadata(&path).unwrap().permissions();
        let mut readonly = original.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&path, readonly).unwrap();
        let result = write_preserving_target(&path, b"replacement");
        fs::set_permissions(&path, original).unwrap();
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn document_save_follows_symlinks_but_refuses_dangling_and_hard_links() {
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("private");
            let link = dir.path().join("document");
            fs::write(&target, b"original").unwrap();
            fs::set_permissions(&target, fs::Permissions::from_mode(0o600)).unwrap();
            symlink("private", &link).unwrap();
            write_preserving_target(&link, b"replacement").unwrap();
            assert_eq!(fs::read(&target).unwrap(), b"replacement");
            assert_eq!(fs::read_link(&link).unwrap(), PathBuf::from("private"));
            assert_eq!(
                fs::metadata(&target).unwrap().permissions().mode() & 0o7777,
                0o600
            );
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
        }
        {
            use std::os::unix::fs::{MetadataExt, symlink};
            let dir = tempfile::tempdir().unwrap();
            let target = dir.path().join("original");
            let hardlink = dir.path().join("hardlink");
            let dangling = dir.path().join("dangling");
            fs::write(&target, b"original").unwrap();
            fs::hard_link(&target, &hardlink).unwrap();
            symlink("missing", &dangling).unwrap();
            assert_eq!(
                write_preserving_target(&hardlink, b"replacement")
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::Unsupported
            );
            assert_eq!(
                write_preserving_target(&dangling, b"replacement")
                    .unwrap_err()
                    .kind(),
                io::ErrorKind::NotFound
            );
            assert_eq!(fs::read(&target).unwrap(), b"original");
            assert_eq!(fs::read(&hardlink).unwrap(), b"original");
            assert_eq!(
                fs::metadata(&target).unwrap().ino(),
                fs::metadata(&hardlink).unwrap().ino()
            );
            assert_eq!(fs::read_link(&dangling).unwrap(), PathBuf::from("missing"));
            assert!(!dir.path().join("missing").exists());
            assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
        }
    }
}

#[cfg(target_os = "linux")]
pub mod save_marker;
