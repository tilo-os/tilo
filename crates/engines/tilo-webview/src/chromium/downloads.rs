//! Take Chromium's completed file on the tab's event route, before the app
//! receives the event. The app can claim the descriptor once by transfer id.
//! Neither the page nor the app gets to name a file to read or remove.

use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

use super::WebViewEvent;

/// The helper's limit on concurrent downloads. A tab that stops collecting
/// its files cannot keep growing the process's open descriptor table.
const MAX_COMPLETED: usize = 32;

#[derive(Default)]
struct Ready {
    closed: bool,
    files: VecDeque<Completion>,
}

struct Completion {
    id: u32,
    file: Option<io::Result<File>>,
}

/// Tabs can share a Chromium profile and its destination directory. Each
/// has a separate queue of completed transfers, even in the same process.
#[derive(Default)]
pub(super) struct Transfers {
    root: Arc<Root>,
    ready: Mutex<Ready>,
}

impl Transfers {
    pub(super) fn for_profile(profile: &Path) -> Self {
        Self::at(tilo_paths::download_dir().unwrap_or_else(|| profile.join("downloads")))
    }

    fn at(directory: PathBuf) -> Self {
        let root = Root {
            directory,
            #[cfg(unix)]
            held: std::sync::OnceLock::new(),
        };
        // Chromium creates a missing directory on the first approval. Pin it
        // now when present, otherwise on the first completed transfer.
        #[cfg(unix)]
        let _ = root.pin();
        Self {
            root: Arc::new(root),
            ready: Mutex::default(),
        }
    }

    pub(super) fn directory(&self) -> &Path {
        &self.root.directory
    }

    pub(super) fn another_tab(&self) -> Self {
        Self {
            root: Arc::clone(&self.root),
            ready: Mutex::default(),
        }
    }

    pub(super) fn receive(&self, event: &mut WebViewEvent) {
        let WebViewEvent::DownloadUpdated {
            id,
            state,
            approved,
            extension: false,
            name,
            path,
            ..
        } = event
        else {
            return;
        };
        // Also withhold any temporary .crdownload name reported in progress.
        let path = std::mem::take(path);
        if !*approved || state != "complete" {
            return;
        }
        // Reserve the id before touching the filesystem. Retain it after
        // collection so that a repeated completion cannot take a replacement.
        let mut ready = self.ready.lock_recover();
        if ready.closed || ready.files.iter().any(|entry| entry.id == *id) {
            return;
        }
        if ready.files.len() >= MAX_COMPLETED {
            ready.files.pop_front();
        }
        ready.files.push_back(Completion {
            id: *id,
            file: None,
        });
        drop(ready);

        let file = self.root.claim(&path, name);
        let mut ready = self.ready.lock_recover();
        if let Some(entry) = ready.files.iter_mut().find(|entry| entry.id == *id) {
            entry.file = Some(file);
        }
    }

    pub(super) fn take(&self, id: u32) -> io::Result<File> {
        self.ready
            .lock_recover()
            .files
            .iter_mut()
            .find(|entry| entry.id == id)
            .and_then(|entry| entry.file.take())
            .ok_or(io::ErrorKind::NotFound)?
    }

    pub(super) fn close(&self) {
        let mut ready = self.ready.lock_recover();
        ready.closed = true;
        ready.files.clear();
    }
}

#[derive(Default)]
struct Root {
    directory: PathBuf,
    #[cfg(unix)]
    held: std::sync::OnceLock<File>,
}

#[cfg(not(unix))]
impl Root {
    fn claim(&self, _: &str, _: &str) -> io::Result<File> {
        Err(io::ErrorKind::Unsupported.into())
    }
}

#[cfg(unix)]
mod native {
    use rustix::fs::{AtFlags, FileType, Stat, fstat, statat, unlinkat};
    use std::fs::File;
    use std::io;
    use std::os::unix::fs::MetadataExt as _;
    use std::path::{Component, Path};
    use tilo_files::native::nofollow;

    use super::Root;

    /// Check a name against the object we already hold. A replaced scratch
    /// directory or file belongs to someone else.
    fn same_entry(parent: &File, name: &str, held: &Stat) -> io::Result<bool> {
        let named = statat(parent, name, AtFlags::SYMLINK_NOFOLLOW)?;
        Ok(named.st_dev == held.st_dev && named.st_ino == held.st_ino)
    }

    impl Root {
        pub(super) fn pin(&self) -> io::Result<&File> {
            if !self.directory.is_absolute()
                || self
                    .directory
                    .components()
                    .any(|p| p == Component::ParentDir)
            {
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let directory = nofollow::open_read(&self.directory)?;
            let named = directory.metadata()?;
            if !named.is_dir() {
                return Err(io::ErrorKind::NotADirectory.into());
            }
            let pinned = self.held.get_or_init(|| directory);
            let original = pinned.metadata()?;
            if original.dev() != named.dev() || original.ino() != named.ino() {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            Ok(pinned)
        }

        /// Match the exact path emitted by Downloads::DownloadDecision. The
        /// helper uses mkdtemp and the sanitized leaf in download_name.h.
        fn scratch<'a>(&self, path: &'a str, name: &str) -> io::Result<&'a str> {
            let scratch = Path::new(path)
                .parent()
                .and_then(Path::file_name)
                .and_then(|s| s.to_str())
                .ok_or(io::ErrorKind::InvalidData)?;
            if !scratch
                .strip_prefix("tilo-download-")
                .is_some_and(|suffix| {
                    suffix.len() == 6 && suffix.bytes().all(|b| b.is_ascii_alphanumeric())
                })
                || matches!(name, "" | "." | "..")
                || name.len() > 180
                || name
                    .bytes()
                    .any(|b| matches!(b, b'/' | b'\\') || b.is_ascii_control())
                || self.directory.join(scratch).join(name).as_os_str() != path
            {
                return Err(io::ErrorKind::InvalidData.into());
            }
            Ok(scratch)
        }

        pub(super) fn claim(&self, path: &str, name: &str) -> io::Result<File> {
            let scratch = self.scratch(path, name)?;
            let base = self.pin()?;
            let dir = nofollow::open_beneath(base, Path::new(scratch), true)?;
            let owner = tilo_process::effective_uid();
            let parent = fstat(&dir)?;
            if parent.st_uid != owner || parent.st_mode & 0o077 != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let target = statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW)?;
            if FileType::from_raw_mode(target.st_mode) != FileType::RegularFile
                || target.st_nlink != 1
                || target.st_uid != owner
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            let file = nofollow::open_beneath(&dir, Path::new(name), false)?;
            let opened = fstat(&file)?;
            if opened.st_dev != target.st_dev
                || opened.st_ino != target.st_ino
                || FileType::from_raw_mode(opened.st_mode) != FileType::RegularFile
                || opened.st_uid != owner
                || opened.st_nlink != 1
                || !same_entry(base, scratch, &parent)?
                || !same_entry(&dir, name, &opened)?
            {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            unlinkat(&dir, name, AtFlags::empty())?;
            if file.metadata()?.nlink() != 0 {
                return Err(io::ErrorKind::PermissionDenied.into());
            }
            // Chromium may already have removed the directory. Only remove
            // this same directory, and only when empty.
            if same_entry(base, scratch, &parent).unwrap_or(false) {
                let _ = unlinkat(base, scratch, AtFlags::REMOVEDIR);
            }
            Ok(file)
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::collections::HashMap;
    use std::fs;
    use std::io;
    use std::os::unix::fs::{DirBuilderExt as _, MetadataExt as _, symlink};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU32};
    use std::sync::mpsc::sync_channel;
    use std::sync::{Arc, Mutex};

    use serde_json::json;

    use super::Transfers;
    use crate::chromium::{ChromiumEngine, CommandQueue, Runtime, Shared, route_native_event};
    use crate::{WebViewEngine as _, WebViewEvent};

    const LEAF: &str = "field notes – ö.pdf";
    const STAGE: &str = "tilo-download-aBc123";

    /// A tab with its own temporary download directory. Events arrive through
    /// the real helper protocol, without needing a running CEF process.
    fn first_tab(root: &Path) -> ChromiumEngine {
        let shared = Arc::new(Shared {
            downloads: Transfers::at(root.to_owned()),
            ..Shared::default()
        });
        let tx = Arc::new(CommandQueue::default());
        let runtime = Arc::new(Runtime {
            tx: tx.clone(),
            process: shared.clone(),
            supervisor: Mutex::default(),
            routes: Arc::new(Mutex::new(HashMap::from([(1, Arc::downgrade(&shared))]))),
            next_tab: AtomicU32::new(2),
            download_events: Arc::default(),
            server: Arc::default(),
            link: None,
            service_session: None,
            exited: Arc::new(AtomicBool::new(false)),
        });
        ChromiumEngine {
            tx,
            runtime,
            shared,
            tab: 1,
        }
    }

    fn stage(root: &Path) -> std::io::Result<PathBuf> {
        let scratch = root.join(STAGE);
        fs::DirBuilder::new()
            .mode(0o700)
            .recursive(true)
            .create(&scratch)?;
        Ok(scratch)
    }

    #[test]
    fn only_the_owning_tab_can_consume_an_approved_page_transfer_once() {
        let tree = tempfile::tempdir().unwrap();
        let base = tree.path().canonicalize().unwrap().join("Downloads");
        let first = first_tab(&base);
        let second = first.create_tab().unwrap();
        let scratch = stage(&base).unwrap();
        let path = scratch.join(LEAF);
        fs::write(&path, b"original").unwrap();
        let (ready, _receiver) = sync_channel(1);
        let report = |id: u32, state: &str, approved: bool, extension: bool| {
            route_native_event(
                &json!({"event":"download","tab":2,"id":id,"state":state,"path":path,
                        "name":LEAF,"url":"https://example.test/file","retryable":false,
                        "approved":approved,"extension":extension,"received":8,"total":8,"error":""}),
                &first.runtime.routes, &first.runtime.download_events, &ready,
            ).unwrap();
        };
        for (state, approved, extension) in [
            ("progress", true, false),
            ("cancelled", true, false),
            ("complete", false, false),
            ("complete", true, true),
        ] {
            report(9, state, approved, extension);
            assert!(second.take_completed_download(9).is_err());
            assert!(path.is_file());
        }
        assert!(matches!(second.drain_events().as_slice(), [
            WebViewEvent::DownloadUpdated { extension: true, path: saved, .. }
        ] if Path::new(saved) == path));

        report(9, "complete", true, false);
        assert!(
            !scratch.exists(),
            "the descriptor is already anonymous on delivery"
        );
        assert!(matches!(second.drain_events().as_slice(), [
            WebViewEvent::DownloadUpdated { id: 9, path, .. }
        ] if path.is_empty()));
        assert!(first.take_completed_download(9).is_err());
        assert!(second.take_completed_download(10).is_err());
        fs::write(stage(&base).unwrap().join(LEAF), b"replacement").unwrap();
        report(9, "complete", true, false);
        let taken = second.take_completed_download(9).unwrap();
        assert_eq!(taken.metadata().unwrap().nlink(), 0);
        assert_eq!(io::read_to_string(taken).unwrap(), "original");
        report(9, "complete", true, false);
        assert!(second.take_completed_download(9).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"replacement");

        report(10, "complete", true, false);
        assert!(!scratch.exists());
        route_native_event(
            &json!({"event":"closed","tab":2}),
            &first.runtime.routes,
            &first.runtime.download_events,
            &ready,
        )
        .unwrap();
        assert!(second.take_completed_download(10).is_err());
    }

    #[test]
    fn a_staged_file_must_be_the_only_link_to_a_regular_file_beneath_the_known_root() {
        let tree = tempfile::tempdir().unwrap();
        let parent = tree.path().canonicalize().unwrap();
        let base = parent.join("Downloads");
        let scratch = stage(&base).unwrap();
        let path = scratch.join(LEAF);
        let victim = parent.join(LEAF);
        fs::write(&victim, b"unrelated").unwrap();
        let transfers = Transfers::at(base.clone());
        let claim = || transfers.root.claim(path.to_str().unwrap(), LEAF);

        symlink(&victim, &path).unwrap();
        assert!(claim().is_err());
        assert!(path.is_symlink());
        fs::remove_file(&path).unwrap();
        fs::hard_link(&victim, &path).unwrap();
        assert!(claim().is_err());
        fs::remove_file(&path).unwrap();
        fs::create_dir(&path).unwrap();
        assert!(claim().is_err());
        fs::remove_dir(&path).unwrap();
        fs::remove_dir(&scratch).unwrap();
        symlink(&parent, &scratch).unwrap();
        assert!(claim().is_err());
        fs::remove_file(&scratch).unwrap();

        fs::write(stage(&base).unwrap().join(LEAF), b"download").unwrap();
        let original = parent.join("original");
        fs::rename(&base, &original).unwrap();
        symlink(&original, &base).unwrap();
        assert!(claim().is_err());
        fs::remove_file(&base).unwrap();
        fs::write(stage(&base).unwrap().join(LEAF), b"other directory").unwrap();
        assert!(claim().is_err());
        assert_eq!(
            fs::read(original.join(STAGE).join(LEAF)).unwrap(),
            b"download"
        );
        assert_eq!(fs::read(&path).unwrap(), b"other directory");
        assert_eq!(fs::read(&victim).unwrap(), b"unrelated");
    }

    #[test]
    fn reject_traversal_and_keep_other_files_beside_a_completed_download() {
        let tree = tempfile::tempdir().unwrap();
        let root = tree.path().canonicalize().unwrap();
        let scratch = stage(&root).unwrap();
        let transfers = Transfers::at(root.clone());
        let path = scratch.join(LEAF);
        fs::write(&path, b"one").unwrap();
        fs::write(scratch.join("keep"), b"two").unwrap();
        for invalid in [
            root.join(LEAF),
            root.join("elsewhere").join(STAGE).join(LEAF),
            root.join("tilo-download-abc").join(LEAF),
            root.join("tilo-download-abc1234").join(LEAF),
            root.join("tilo-download-aBc12!").join(LEAF),
            scratch.join("..").join(STAGE).join(LEAF),
            scratch.join(".").join(LEAF),
            scratch.join("keep"),
        ] {
            assert!(
                transfers
                    .root
                    .claim(invalid.to_str().unwrap(), LEAF)
                    .is_err()
            );
        }
        for unsafe_leaf in [
            "",
            ".",
            "..",
            "nested/file",
            "file\\part",
            "name\n",
            "../other",
        ] {
            let invalid = scratch.join(unsafe_leaf);
            assert!(
                transfers
                    .root
                    .claim(invalid.to_str().unwrap(), unsafe_leaf)
                    .is_err()
            );
        }
        let file = transfers.root.claim(path.to_str().unwrap(), LEAF).unwrap();
        assert_eq!(io::read_to_string(file).unwrap(), "one");
        assert_eq!(fs::read(scratch.join("keep")).unwrap(), b"two");
        assert!(!path.exists());
    }
}
