//! The imported selections a browsing profile has already used. Only the id and digest
//! live here. Clearing a site's cookies must not ask the vault to put them back.

use advisory_lock::{FileLock, TryLockError};
use std::fs::File;
use std::io::{self, Read as _, Write as _};
use std::path::Path;

/// The window importing into this profile, until its last engine answer.
pub struct SignInRecord {
    _lock: FileLock,
    path: std::path::PathBuf,
}

fn open(path: &Path, append: bool) -> io::Result<File> {
    #[cfg(unix)]
    let file = {
        use rustix::fs::{Mode, OFlags};
        let access = if append {
            OFlags::RDWR | OFlags::APPEND | OFlags::CREATE
        } else {
            OFlags::RDONLY
        };
        File::from(rustix::fs::open(
            path,
            access | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK,
            Mode::from_raw_mode(0o600),
        )?)
    };
    #[cfg(not(unix))]
    let file = std::fs::OpenOptions::new()
        .read(true)
        .append(append)
        .create(append)
        .open(path)?;
    let meta = file.metadata()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if meta.nlink() != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    if !meta.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(file)
}

fn valid(line: &str) -> bool {
    line.split_once(':').is_some_and(|(id, digest)| {
        crate::sessions::valid_id(id)
            && digest.len() == 64
            && digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

fn read(mut file: &File) -> io::Result<Vec<String>> {
    let mut saved = String::new();
    file.read_to_string(&mut saved)?;
    if !saved.ends_with('\n') || !saved.lines().all(valid) {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(saved.lines().map(str::to_owned).collect())
}

impl SignInRecord {
    /// Read the selections already applied. Only a missing file starts empty.
    ///
    /// # Errors
    /// The profile's record is unreadable, incomplete or unsupported.
    pub fn held(path: &Path) -> io::Result<Vec<String>> {
        match open(path, false) {
            Ok(file) => read(&file),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    /// Recheck under the lock after the vault answers. When another window
    /// is importing the same profile, that window alone finishes the import.
    ///
    /// # Errors
    /// The record cannot be opened, locked or read.
    pub fn claim(path: &Path) -> io::Result<Option<(Self, Vec<String>)>> {
        // A failed first import must leave the receipt absent. An existing empty
        // receipt may have been truncated and is never a fresh start.
        match FileLock::try_exclusive(open(&path.with_added_extension("lock"), true)?) {
            Ok(lock) => {
                let held = Self::held(path)?;
                Ok(Some((
                    Self {
                        _lock: lock,
                        path: path.to_owned(),
                    },
                    held,
                )))
            }
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(error)) => Err(error),
        }
    }

    /// Record a selection the engine accepted, before releasing the lock.
    ///
    /// # Errors
    /// The selection is malformed or storage did not confirm the write.
    pub fn remember(&mut self, mark: &str) -> io::Result<()> {
        if !valid(mark) {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut file = open(&self.path, true)?;
        file.write_all(format!("{mark}\n").as_bytes())?;
        file.sync_all()
    }
}
