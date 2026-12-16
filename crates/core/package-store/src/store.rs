//! Installing, removing and collecting the device's packages.

use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use tilo_clock::unix_now;

use tilo_app_package::{
    BlobFetcher, BlobHash, BlobSink, HashingReader, PackageId, PackageMeta, Tapp, TappError,
};

use crate::StoreError;
use crate::content::{self, Content};
use crate::integrity;
use crate::layout::{COLLECTION_FILE, Layout, MANIFEST_FILE, SIGNED_ROOT_FILE};
use crate::lease;
use crate::mounts::InUse;
use crate::registry::{InstalledPackage, Registry};

/// The store's size cap when nothing configures one: the app host's
/// `--max-store-bytes` default, and what `app gc` applies.
pub const DEFAULT_MAX_STORE_BYTES: u64 = 4 * 1024 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Orphans {
    pub removed: Vec<PathBuf>,
    /// Bytes those held.
    pub removed_bytes: u64,
    /// Unnamed trees kept because a running app has them mounted or a
    /// launch holds them.
    pub kept_in_use: Vec<PathBuf>,
    /// Bytes of install staging under `tmp/` that crashed installs left,
    /// removed.
    pub staging_bytes: u64,
}

struct StoredBlobs<'a, 'b> {
    content: &'a Content<'b>,
}

impl tilo_app_package::BlobSource for StoredBlobs<'_, '_> {
    fn open_blob(
        &self,
        hash: &BlobHash,
    ) -> std::io::Result<Option<tilo_app_package::OpenBlob<'_>>> {
        let opened = self
            .content
            .open(hash)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        Ok(opened.map(|(len, file)| tilo_app_package::OpenBlob {
            len,
            reader: Box::new(file),
        }))
    }
}

fn image_install_time(
    image_build: bool,
    epoch: Option<&str>,
    wall_clock: u64,
) -> Result<u64, StoreError> {
    if !image_build {
        return Ok(wall_clock);
    }
    epoch
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or(StoreError::InvalidImageBuildEpoch)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Admission {
    pub pinned: bool,
    /// Attestor id when an attestor chain vouched for the package.
    pub attested_by: String,
    /// Where the bytes came from, recorded for provenance.
    pub source: String,
    pub held: bool,
}

#[derive(Clone, Debug)]
pub enum InstallSelection {
    Installed(Box<Installed>),
    Preserved(Box<InstalledPackage>),
}

#[derive(Clone, Debug)]
pub struct Installed {
    pub package: InstalledPackage,
    pub replaced: Option<InstalledPackage>,
    pub blobs: usize,
    /// Of those, how many the store already held before this install.
    pub blobs_already_stored: usize,
    pub blobs_fetched: usize,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Removed {
    pub package: Option<InstalledPackage>,
    pub evicted_blobs: usize,
}

/// A handle on one package store root. Cheap; every mutation takes the
/// store's lock for its own duration, so a long-lived handle (the app host)
/// never blocks another process (`app`) between operations.
#[derive(Clone, Debug)]
pub struct PackageStore {
    layout: Layout,
}

/// The ids the signed manifest of `row` names as the app's earlier ones (`[package]
/// previously`); none for an unreadable manifest.
fn previously_of(row: &InstalledPackage) -> Vec<String> {
    std::fs::read_to_string(&row.manifest_path)
        .ok()
        .and_then(|raw| tilo_app_package::Manifest::from_toml_str(&raw).ok())
        .map(|manifest| manifest.package.previously)
        .unwrap_or_default()
}

/// Holds the store's exclusive lock until dropped.
pub(crate) struct StoreLock {
    _lock: advisory_lock::FileLock,
}

impl StoreLock {
    fn acquire(layout: &Layout) -> Result<Self, StoreError> {
        create_shared_dir(layout.root()).map_err(crate::io_at("create", layout.root()))?;
        let lock =
            advisory_lock::FileLock::open(&layout.lock(), advisory_lock::LockMode::Exclusive)
                .map_err(crate::io_at("lock", layout.lock()))?;
        Ok(Self { _lock: lock })
    }
}

/// The sink the codec streams carried blobs into: the caller's admission
/// runs on the metadata before the first blob, and each referenced blob the
/// store lacks is ingested and checked against its name.
struct IngestSink<'a, 'c, F> {
    content: &'a Content<'c>,
    admit: Option<F>,
    admission: Option<Admission>,
    refused: Option<String>,
    referenced: BTreeSet<BlobHash>,
    already: BTreeSet<BlobHash>,
    ingested: BTreeSet<BlobHash>,
}

impl<F> IngestSink<'_, '_, F>
where
    F: FnOnce(&PackageMeta) -> Result<Admission, String>,
{
    fn admit(&mut self, meta: &PackageMeta) -> std::io::Result<()> {
        if self.admission.is_some() || self.refused.is_some() {
            return Ok(());
        }
        let Some(admit) = self.admit.take() else {
            return Ok(());
        };
        match admit(meta) {
            Ok(admission) => {
                self.referenced = meta.payload_hashes();
                self.admission = Some(admission);
                Ok(())
            }
            Err(reason) => {
                self.refused = Some(reason.clone());
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    reason,
                ))
            }
        }
    }
}

impl<F> BlobSink for IngestSink<'_, '_, F>
where
    F: FnOnce(&PackageMeta) -> Result<Admission, String>,
{
    fn metadata(&mut self, meta: &PackageMeta) -> std::io::Result<()> {
        self.admit(meta)
    }

    fn accept(&mut self, hash: &BlobHash, len: u64, bytes: &mut dyn Read) -> std::io::Result<()> {
        if self.admission.is_none() {
            return Err(std::io::Error::other(
                "payload blob before package admission",
            ));
        }
        if !self.referenced.contains(hash) {
            return Ok(());
        }
        if self.content.len(hash).map_err(std::io::Error::other)? == Some(len) {
            self.already.insert(*hash);
            return Ok(());
        }
        let stored = self
            .content
            .ingest(len, bytes)
            .map_err(std::io::Error::other)?;
        if stored != *hash {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("payload blob {hash} does not match its name"),
            ));
        }
        self.ingested.insert(*hash);
        Ok(())
    }
}

struct FetchSink<'a, 'c> {
    content: &'a Content<'c>,
    wanted: BTreeSet<BlobHash>,
    received: BTreeSet<BlobHash>,
}

impl BlobSink for FetchSink<'_, '_> {
    fn accept(&mut self, hash: &BlobHash, len: u64, bytes: &mut dyn Read) -> std::io::Result<()> {
        if !self.wanted.contains(hash) || self.received.contains(hash) {
            return std::io::copy(bytes, &mut std::io::sink()).map(drop);
        }
        let mut hashing = HashingReader::new(bytes);
        let stored = self
            .content
            .ingest(len, &mut hashing)
            .map_err(std::io::Error::other)?;
        if stored != *hash || hashing.finish().0 != *hash {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                format!("fetched blob {hash} does not match its name"),
            ));
        }
        self.received.insert(*hash);
        Ok(())
    }
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Remove a directory tree, a file or a link, never following a link.
fn remove_entry(path: &Path) -> std::io::Result<()> {
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_dir() => remove_tree(path),
        Ok(_) => match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

/// The staging name `materialise` gives a same-id tree it replaced.
const RETIRED_TREE: &str = "retired-tree";

/// Unique name for a staging path under `tmp/`.
fn staging_name(id: PackageId, what: &str) -> String {
    let nanos = tilo_clock::unix_now_ns() % 1_000_000_000;
    format!("{}.{what}.{}.{nanos}", id.to_hex(), std::process::id())
}

fn swap_in(staged: &Path, live: &Path, retired: &Path) -> Result<bool, StoreError> {
    let had_live = std::fs::symlink_metadata(live).is_ok();
    if had_live {
        std::fs::rename(live, retired).map_err(crate::io_at("move aside", live))?;
    }
    if let Err(error) = std::fs::rename(staged, live) {
        if had_live {
            let _ = std::fs::rename(retired, live);
        }
        return Err(crate::io_at("rename", staged)(error));
    }
    Ok(had_live)
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> std::io::Result<()> {
    Ok(())
}

/// Create the directory `path` where any account on the device may traverse it.
///
/// A device's packages are its signed public bytes: the installer already leaves their files
/// readable to everyone (0444, or 0555 where one runs), and the launcher opens them for a sandbox
/// that serves the device as another account. A directory made under a restrictive umask would
/// close every file under it to that sandbox, and the launcher then refuses the bind with
/// "Permission denied" — which is how a device-store launch of an app's own origin failed. The
/// store's directories are therefore made explicitly, not as the umask happens to fall.
fn create_shared_dir(path: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(path)?;
    set_mode(path, 0o755)
}

impl PackageStore {
    pub fn at(root: impl Into<PathBuf>) -> Self {
        Self {
            layout: Layout::new(root),
        }
    }

    /// The per-user store the environment names; see
    /// [`crate::layout::default_user_root`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NoHome`] when no store can be located.
    pub fn from_env() -> Result<Self, StoreError> {
        crate::layout::default_user_root()
            .map(Self::at)
            .ok_or(StoreError::NoHome)
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub(crate) fn lock(&self) -> Result<StoreLock, StoreError> {
        StoreLock::acquire(&self.layout)
    }

    pub fn registry(&self) -> Result<Registry, StoreError> {
        Ok(Registry::load_in(&self.layout)?)
    }

    /// Install the `.tapp` streamed from `tapp`.
    ///
    /// `admit` sees the verified-in-structure metadata before any payload
    /// byte is stored and decides trust: return `Err(reason)` to refuse.
    /// Blobs the archive does not carry and the store lacks come from
    /// `fetcher`; without one, a thin package installs only when the store
    /// already holds its whole payload.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] when `admit` refuses,
    /// [`StoreError::Tapp`] for a malformed archive or a blob that does not
    /// match its name, [`StoreError::MissingBlobs`] when payload remains
    /// unavailable, [`StoreError::Payload`] when the payload exceeds its
    /// budget, and I/O or content-store errors. A precommit content barrier
    /// failure leaves the registry selection unchanged. Garbage collection
    /// errors can occur after the new selection is committed. If final close
    /// fails after otherwise successful work, [`StoreError::CommittedSelection`]
    /// identifies the selected app, version and package root.
    pub fn install<F>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
    ) -> Result<Installed, StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        self.install_with_flush(tapp, admit, fetcher, content::flush)
    }

    fn install_with_flush<F, B>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
        flush: B,
    ) -> Result<Installed, StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
        B: FnOnce(&Content<'_>) -> Result<(), StoreError> + Send,
    {
        self.install_with_hooks(tapp, admit, fetcher, flush, close_install_result)
    }

    fn install_with_hooks<F, B, C>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
        flush: B,
        after_close: C,
    ) -> Result<Installed, StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
        B: FnOnce(&Content<'_>) -> Result<(), StoreError> + Send,
        C: FnOnce(Option<&Installed>, Result<(), StoreError>) -> Result<(), StoreError> + Send,
    {
        let _lock = self.lock()?;
        let admit = |meta: &PackageMeta| {
            let kind = meta.manifest.package.kind;
            if kind.is_image() {
                return Err(format!(
                    "{} is a {kind} image, which environments stack and nothing launches; \
                     it is not installed as an application",
                    meta.manifest.package.id
                ));
            }
            admit(meta)
        };
        content::session_with_close(
            &self.layout.content(),
            &self.layout.tmp(),
            |content| {
                let (meta, admission, blobs_already_stored, blobs_fetched) =
                    self.ingest_with_content(content, tapp, admit, fetcher, false)?;
                // The registry is the commit point: content writes must finish before
                // the row becomes visible. Final close runs after GC and on every
                // error; an error from work still takes precedence over close.
                flush(content)?;
                self.prove_payload(&meta)?;
                let blobs = meta.payload_hashes().len();
                let (package, replaced) = self.commit(&meta, admission)?;
                self.collect_garbage_with_content(content)?;
                Ok(Installed {
                    package,
                    replaced,
                    blobs,
                    blobs_already_stored,
                    blobs_fetched,
                })
            },
            after_close,
        )
    }

    /// Install the environment image streamed from `tapp`: an `env-runtime`
    /// or `tool` package, which gets no registry row — nothing launches it —
    /// and is kept, read-only, at [`Layout::payload`] until removed with
    /// [`Self::remove_image`]. Installing an image that is already present
    /// changes nothing, so a tree a running environment stacks is never
    /// replaced underneath it.
    ///
    /// `admit` decides trust exactly as for [`Self::install`].
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::Refused`] for a package that is not an image or
    /// that `admit` refuses, [`StoreError::Payload`] for a malformed image
    /// tree, and otherwise what [`Self::install`] returns.
    pub fn install_image<F>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
    ) -> Result<PackageMeta, StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        let _lock = self.lock()?;
        let admit = |meta: &PackageMeta| {
            let kind = meta.manifest.package.kind;
            if !kind.is_image() {
                return Err(format!(
                    "{} is a {kind} package, not an environment image",
                    meta.manifest.package.id
                ));
            }
            admit(meta)
        };
        let (meta, ..) = self.ingest(tapp, admit, fetcher, true)?;
        Ok(meta)
    }

    /// The image `id`, when this store holds it complete: its signed
    /// record and its materialised tree.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::CorruptPackage`] when a record is present but
    /// does not form the package `id`.
    pub fn image(&self, id: PackageId) -> Result<Option<PackageMeta>, StoreError> {
        crate::image::read_image(&self.layout, id)
    }

    /// Write the image `id` to `out` as a whole `.tapp`, its payload read
    /// back from the content store, and hand `out` back.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotInstalled`] when this store does not hold
    /// the image, [`StoreError::Tapp`] when a payload blob is missing or
    /// does not match its hash, or an I/O or content-store error.
    pub fn export_image<W: std::io::Write + Send>(
        &self,
        id: PackageId,
        out: W,
    ) -> Result<W, StoreError> {
        let _lock = self.lock()?;
        let meta = self
            .image(id)?
            .ok_or_else(|| StoreError::NotInstalled(id.to_string()))?;
        content::session(&self.layout.content(), &self.layout.tmp(), |content| {
            let source = StoredBlobs { content };
            tilo_app_package::tapp::write(out, &meta, Some(&source))
                .map_err(|error| StoreError::Tapp(error.to_string()))
        })
    }

    pub fn images(&self) -> Result<Vec<PackageMeta>, StoreError> {
        crate::image::list_images(&self.layout)
    }

    pub fn remove_image(&self, id: PackageId) -> Result<Removed, StoreError> {
        let _lock = self.lock()?;
        if self.image(id)?.is_some() {
            remove_tree(&self.layout.meta_dir(id))
                .map_err(crate::io_at("remove", self.layout.meta_dir(id)))?;
            remove_tree(&self.layout.payload(id))
                .map_err(crate::io_at("remove", self.layout.payload(id)))?;
        }
        let evicted_blobs = self.collect_garbage_locked()?;
        Ok(Removed {
            package: None,
            evicted_blobs,
        })
    }

    /// Install an explicitly selected development package while preserving a
    /// user's held version. The admission policy still runs first; the held
    /// decision reads the current registry under the normal installation lock.
    /// Existing pins are retained by the same commit path as ordinary installs.
    /// `Preserved` carries the held row observed under the canonical lock.
    ///
    /// # Errors
    /// Returns the same verification, admission and storage errors as [`Self::install`].
    pub fn install_preserving_hold<F>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
    ) -> Result<InstallSelection, StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        let mut preserved = None;
        let result = self.install(
            tapp,
            |meta| {
                let admission = admit(meta)?;
                let registry = self.registry().map_err(|error| error.to_string())?;
                if let Some(row) = registry.find(&meta.manifest.package.id)
                    && row.held
                {
                    preserved = Some(row.clone());
                    return Err("the explicitly held package is preserved".into());
                }
                Ok(admission)
            },
            fetcher,
        );
        match (result, preserved) {
            (Err(StoreError::Refused(_)), Some(row)) => {
                Ok(InstallSelection::Preserved(Box::new(row)))
            }
            (result, _) => result.map(|installed| InstallSelection::Installed(Box::new(installed))),
        }
    }

    /// Decode `tapp`, admit it, store its payload and materialise it.
    /// With `keep_present`, a package already materialised in full is left
    /// exactly as it is. Returns the package, its admission, how many blobs
    /// were already stored and how many were fetched. Call with the lock.
    fn ingest<F>(
        &self,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
        keep_present: bool,
    ) -> Result<(PackageMeta, Admission, usize, usize), StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        let layout = self.layout.clone();
        content::session(&layout.content(), &layout.tmp(), |content| {
            self.ingest_with_content(content, tapp, admit, fetcher, keep_present)
        })
    }

    /// Ingest the package streamed from `tapp` and the payload blobs it
    /// lacks, and materialise its tree. Its blobs are written as one
    /// deferred-durability group: one database sync when the package is in,
    /// not one per blob, which on a device's flash cost an fsync for each of
    /// an app's hundreds of files. Nothing refers to the blobs until the
    /// registry row is committed, after the caller's flush.
    fn ingest_with_content<F>(
        &self,
        content: &Content<'_>,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
        keep_present: bool,
    ) -> Result<(PackageMeta, Admission, usize, usize), StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        content.deferred(|| self.ingest_deferred(content, tapp, admit, fetcher, keep_present))
    }

    fn ingest_deferred<F>(
        &self,
        content: &Content<'_>,
        tapp: impl Read + Send,
        admit: F,
        fetcher: Option<&dyn BlobFetcher>,
        keep_present: bool,
    ) -> Result<(PackageMeta, Admission, usize, usize), StoreError>
    where
        F: FnOnce(&PackageMeta) -> Result<Admission, String> + Send,
    {
        let mut sink = IngestSink {
            content,
            admit: Some(admit),
            admission: None,
            refused: None,
            referenced: BTreeSet::new(),
            already: BTreeSet::new(),
            ingested: BTreeSet::new(),
        };
        let decoded = tilo_app_package::tapp::read(tapp, &mut sink);
        if let Some(reason) = sink.refused.take() {
            return Err(StoreError::Refused(reason));
        }
        let tapp: Tapp = decoded?;
        // A thin archive has no blobs, so admission runs here.
        sink.admit(&tapp.meta)?;
        if let Some(reason) = sink.refused.take() {
            return Err(StoreError::Refused(reason));
        }
        let admission = sink
            .admission
            .take()
            .ok_or_else(|| StoreError::Refused("package was not admitted".into()))?;
        if keep_present && crate::image::read_image(&self.layout, tapp.meta.id)?.is_some() {
            let blobs = tapp.meta.payload_hashes().len();
            return Ok((tapp.meta, admission, blobs, 0));
        }
        let mut already = sink.already;
        let (delivered, missing) =
            Self::fill_missing(content, &tapp.meta, &mut already, &sink.ingested, fetcher)?;
        if !missing.is_empty() {
            return Err(StoreError::MissingBlobs(missing));
        }
        let delivered = delivered.saturating_add(Self::fill_imports(
            content,
            &tapp.meta,
            &mut already,
            &sink.ingested,
            fetcher,
        )?);
        Self::check_budget(content, &tapp.meta)?;
        self.materialise(content, &tapp.meta)?;
        Ok((tapp.meta, admission, already.len(), delivered))
    }

    /// Fetch the modules of the apps `meta` pins that the store does not hold, as thin blobs are
    /// fetched: each is checked against its pinned hash. An import neither held nor fetched stops
    /// the install, naming the package, the app and the build it needs.
    fn fill_imports(
        content: &Content<'_>,
        meta: &PackageMeta,
        already: &mut BTreeSet<BlobHash>,
        ingested: &BTreeSet<BlobHash>,
        fetcher: Option<&dyn BlobFetcher>,
    ) -> Result<usize, StoreError> {
        let left_out = meta.left_out_blobs();
        let mut wanted = BTreeSet::new();
        for import in meta.pinned_imports() {
            if !left_out.contains(&import.module) {
                continue;
            }
            if content.len(&import.module)?.is_none() {
                wanted.insert(import.module);
            } else if !ingested.contains(&import.module) {
                already.insert(import.module);
            }
        }
        if wanted.is_empty() {
            return Ok(0);
        }
        let mut sink = FetchSink {
            content,
            wanted: wanted.clone(),
            received: BTreeSet::new(),
        };
        let failed = match fetcher {
            None => Some(
                ": no registry was named to fetch it from, so install that build of it first"
                    .to_owned(),
            ),
            Some(fetcher) => fetcher
                .fetch(&wanted.iter().copied().collect::<Vec<_>>(), &mut sink)
                .err()
                .map(|error| format!(" and fetching it failed: {error}")),
        };
        let missing = meta.pinned_imports().into_iter().find(|import| {
            wanted.contains(&import.module) && !sink.received.contains(&import.module)
        });
        if let Some(import) = missing {
            return Err(StoreError::MissingImport {
                package: meta.manifest.package.id.clone(),
                used: import.app,
                module: import.module,
                why: failed.unwrap_or_else(|| " and the registry does not offer it".to_owned()),
            });
        }
        Ok(sink.received.len())
    }

    fn fill_missing(
        content: &Content<'_>,
        meta: &PackageMeta,
        already: &mut BTreeSet<BlobHash>,
        ingested: &BTreeSet<BlobHash>,
        fetcher: Option<&dyn BlobFetcher>,
    ) -> Result<(usize, Vec<BlobHash>), StoreError> {
        let left_out = meta.left_out_blobs();
        let mut wanted = BTreeSet::new();
        for hash in meta.payload_hashes() {
            if left_out.contains(&hash) {
                continue;
            }
            if content.len(&hash)?.is_none() {
                wanted.insert(hash);
            } else if !ingested.contains(&hash) {
                // Present and not brought by this archive: it was stored
                // before this install began.
                already.insert(hash);
            }
        }
        let mut delivered = 0usize;
        if let Some(fetcher) = fetcher
            && !wanted.is_empty()
        {
            let list: Vec<BlobHash> = wanted.iter().copied().collect();
            let mut sink = FetchSink {
                content,
                wanted: wanted.clone(),
                received: BTreeSet::new(),
            };
            fetcher.fetch(&list, &mut sink)?;
            delivered = sink.received.len();
            wanted.retain(|hash| !sink.received.contains(hash));
        }
        Ok((delivered, wanted.into_iter().collect()))
    }

    fn check_budget(content: &Content<'_>, meta: &PackageMeta) -> Result<(), StoreError> {
        let mut failed = None;
        let result = tilo_app_package::validate_materialized_payload_within(
            crate::size_limit::app_size_limit(meta),
            &meta.collection,
            |hash| match content.len(hash) {
                Ok(len) => len,
                Err(error) => {
                    failed = Some(error);
                    None
                }
            },
        );
        if let Some(error) = failed {
            return Err(error);
        }
        result.map_err(|error| StoreError::Payload(error.to_string()))
    }

    pub(crate) fn materialise(
        &self,
        content: &Content<'_>,
        meta: &PackageMeta,
    ) -> Result<(), StoreError> {
        let layout = &self.layout;
        create_shared_dir(&layout.packages()).map_err(crate::io_at("create", layout.packages()))?;
        let tmp = layout.tmp();
        let tree = tmp.join(staging_name(meta.id, "tree"));
        let record = tmp.join(staging_name(meta.id, "pkg"));
        let result = (|| -> Result<(), StoreError> {
            create_shared_dir(&tree).map_err(crate::io_at("create", &tree))?;
            let executable = meta.executable_paths();
            let image = Self::image_tree(content, meta, &tree)?;
            let imports: BTreeSet<String> = meta
                .pinned_imports()
                .iter()
                .map(|import| tilo_app_package::import_path(&import.app))
                .collect();
            for (rel, hash) in &meta.collection.entries {
                let target = tree.join(rel);
                if let Some(parent) = target.parent() {
                    create_shared_dir(parent).map_err(crate::io_at("create", parent))?;
                }
                if imports.contains(rel) {
                    self.link_module(content, hash, &target)?;
                } else if !(image.is_some() && rel == tilo_app_package::TREE_FILE) {
                    content.export(hash, &target)?;
                }
                // Read-only: a materialised file is a view of stored
                // content, and the integrity check replays it against the
                // signed collection.
                let runs = match &image {
                    Some(spec) => spec.is_executable(rel),
                    None => executable.iter().any(|path| path == rel),
                };
                set_mode(&target, if runs { 0o555 } else { 0o444 })
                    .map_err(crate::io_at("set mode of", &target))?;
            }
            if let Some(spec) = &image {
                spec.apply(&tree)?;
                // The blob store's commit precedes export. A power cut can
                // otherwise leave a published Linux guest image with unwritten
                // files. Flush the staged tree in one batch before either
                // rename, so a failed flush leaves the old image selected.
                #[cfg(target_os = "linux")]
                {
                    let dir = std::fs::File::open(&tree).map_err(crate::io_at("open", &tree))?;
                    rustix::fs::syncfs(dir)
                        .map_err(std::io::Error::from)
                        .map_err(crate::io_at("flush image filesystem for", &tree))?;
                }
            }
            create_shared_dir(&record).map_err(crate::io_at("create", &record))?;
            let signed_root = record.join(SIGNED_ROOT_FILE);
            tilo_files::native::atomic::write(&signed_root, &meta.signed_root_bytes())
                .map_err(crate::io_at("write", &signed_root))?;
            let manifest = record.join(MANIFEST_FILE);
            tilo_files::native::atomic::write(&manifest, &meta.manifest_bytes)
                .map_err(crate::io_at("write", &manifest))?;
            let collection = record.join(COLLECTION_FILE);
            tilo_files::native::atomic::write(&collection, &meta.collection_bytes)
                .map_err(crate::io_at("write", &collection))?;
            let retired_tree = tmp.join(staging_name(meta.id, RETIRED_TREE));
            // A launch holding or running the replaced copy keeps it: the
            // staging sweep removes it once nothing does.
            if swap_in(&tree, &layout.payload(meta.id), &retired_tree)?
                && !lease::busy(layout, meta.id)?
                && !InUse::now().holds(&retired_tree)
            {
                remove_tree(&retired_tree).map_err(crate::io_at("remove", &retired_tree))?;
            }
            let retired_record = tmp.join(staging_name(meta.id, "retired-pkg"));
            if swap_in(&record, &layout.meta_dir(meta.id), &retired_record)? {
                remove_tree(&retired_record).map_err(crate::io_at("remove", &retired_record))?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = remove_tree(&tree);
            let _ = remove_tree(&record);
        }
        result
    }

    /// Make `target` the module `hash` that every package using that build shares: a link to its
    /// one file under [`Layout::modules`], written there the first time a package pins it. A
    /// filesystem without links gets a copy.
    fn link_module(
        &self,
        content: &Content<'_>,
        hash: &BlobHash,
        target: &Path,
    ) -> Result<(), StoreError> {
        let shared = self.layout.module(hash);
        if std::fs::symlink_metadata(&shared).is_err() {
            let modules = self.layout.modules();
            create_shared_dir(&modules).map_err(crate::io_at("create", &modules))?;
            let staged = self.layout.tmp().join(format!(
                "module.{}.{}.{}",
                hash.to_hex(),
                std::process::id(),
                tilo_clock::unix_now_ns() % 1_000_000_000
            ));
            content.export(hash, &staged)?;
            set_mode(&staged, 0o444).map_err(crate::io_at("set mode of", &staged))?;
            std::fs::rename(&staged, &shared).map_err(crate::io_at("move into place", &shared))?;
        }
        if std::fs::hard_link(&shared, target).is_err() {
            content.export(hash, target)?;
        }
        Ok(())
    }

    /// Remove every shared module no installed package pins any more.
    fn collect_modules(&self, live: &BTreeSet<BlobHash>) -> Result<(), StoreError> {
        let modules = self.layout.modules();
        let entries = match std::fs::read_dir(&modules) {
            Ok(entries) => entries,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(crate::io_at("list", &modules)(error)),
        };
        for entry in entries {
            let path = entry.map_err(crate::io_at("list", &modules))?.path();
            let pinned = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(BlobHash::from_hex)
                .is_some_and(|hash| live.contains(&hash));
            if !pinned {
                remove_entry(&path).map_err(crate::io_at("remove", &path))?;
            }
        }
        Ok(())
    }

    fn image_tree(
        content: &Content<'_>,
        meta: &PackageMeta,
        tree: &Path,
    ) -> Result<Option<tilo_app_package::TreeSpec>, StoreError> {
        if !meta.manifest.package.kind.is_image() {
            return Ok(None);
        }
        let payload = |error: tilo_app_package::ImageError| StoreError::Payload(error.to_string());
        let hash = meta
            .collection
            .entries
            .get(tilo_app_package::TREE_FILE)
            .ok_or_else(|| {
                StoreError::Payload(format!("image has no {}", tilo_app_package::TREE_FILE))
            })?;
        let path = tree.join(tilo_app_package::TREE_FILE);
        content.export(hash, &path)?;
        let spec = tilo_app_package::TreeSpec::from_bytes(
            &std::fs::read(&path).map_err(crate::io_at("read", &path))?,
        )
        .map_err(payload)?;
        spec.check(&meta.collection).map_err(payload)?;
        Ok(Some(spec))
    }

    /// Prove the payload just placed against its signed collection, before the registry selects
    /// it, and leave the verification record a start reads (`integrity::verify_recorded`): the
    /// app's first start then reads none of the bytes this proved, and a payload that does not
    /// match is never selected. An image build's store is copied to other machines, where the
    /// files are other files and this machine's record proves nothing, so it leaves none.
    fn prove_payload(&self, meta: &PackageMeta) -> Result<(), StoreError> {
        if std::env::var_os("TILO_IMAGE_BUILD").as_deref() == Some(std::ffi::OsStr::new("1")) {
            return Ok(());
        }
        let Some(records) = runtime_bundle::record::directory() else {
            return Ok(());
        };
        let package = self.row_for(meta, Admission::default(), 0);
        let report =
            crate::integrity::verify_recorded(&package, &package.payload_root, Some(&records))
                .map_err(|error| StoreError::Payload(error.to_string()))?;
        if !report.is_intact() {
            return Err(StoreError::Payload(format!(
                "the payload placed for {} does not match what its publisher signed: {:?} {:?}",
                package.id, report.faults, report.unexpected
            )));
        }
        Ok(())
    }

    fn commit(
        &self,
        meta: &PackageMeta,
        admission: Admission,
    ) -> Result<(InstalledPackage, Option<InstalledPackage>), StoreError> {
        let mut registry = self.registry()?;
        // Only the image-wide store is built with this flag. Ordinary user
        // installs continue to record wall-clock time; two independent image
        // builds must write identical registry rows for the same source.
        let now = image_install_time(
            std::env::var_os("TILO_IMAGE_BUILD").as_deref() == Some(std::ffi::OsStr::new("1")),
            std::env::var("SOURCE_DATE_EPOCH").ok().as_deref(),
            unix_now(),
        )?;
        // An app published before under other ids (`previously`) takes over what is kept under
        // them only from the same publisher: an app of another publisher's installed under one
        // of them refuses the install.
        let publisher = hex::encode(meta.publisher());
        let mut succeeded = Vec::new();
        for old in &meta.manifest.package.previously {
            if let Some(row) = registry.find(old) {
                if row.publisher_key_hex != publisher {
                    return Err(StoreError::Refused(format!(
                        "{} names {old} as an id it had before, but {old} is installed from \
                         another publisher",
                        meta.manifest.package.id
                    )));
                }
                succeeded.push(old.clone());
            }
        }
        // An earlier id an installed app of the same publisher took over (or names as its earlier
        // one) is not installed again beside it: the app under that id is the renamed one now.
        let id = &meta.manifest.package.id;
        if let Some(by) = registry.taken_over_by(id).map(str::to_owned).or_else(|| {
            registry
                .entries()
                .iter()
                .find(|row| {
                    row.id != *id
                        && row.publisher_key_hex == publisher
                        && previously_of(row).iter().any(|old| old == id)
                })
                .map(|row| row.id.clone())
        }) {
            return Err(StoreError::Refused(format!(
                "{id} is an earlier id of {by}, which is installed: {by} is that app now"
            )));
        }
        let previous = registry.find(&meta.manifest.package.id).cloned();
        let pinned = admission.pinned || previous.as_ref().is_some_and(|row| row.pinned);
        let mut package = self.row_for(
            meta,
            Admission {
                pinned,
                ..admission
            },
            now,
        );
        // An update is not a use: the size sweep evicts the app the person
        // opened least recently, and a background update of an app they
        // never open must not make it look freshly used. A row that never
        // recorded one (`0`) dates from the install as before.
        if let Some(previous) = previous.as_ref().filter(|row| row.last_used != 0) {
            package.last_used = self.last_used(previous);
        }
        let replaced = registry.upsert(package.clone());
        // The app under its earlier id is this one now: one app, not two over the same records.
        let mut retired = Vec::new();
        for old in &succeeded {
            if let Some(row) = registry.remove(old) {
                retired.push(row);
            }
            registry.take_over(old, &package.id);
        }
        registry.save(&self.layout.registry())?;
        if let Some(old) = &replaced
            && old.package_id_hex != package.package_id_hex
        {
            self.retire_tree(old)?;
        }
        for row in &retired {
            self.retire_tree(row)?;
        }
        Ok((package, replaced))
    }

    pub(crate) fn row_for(
        &self,
        meta: &PackageMeta,
        admission: Admission,
        installed_at: u64,
    ) -> InstalledPackage {
        InstalledPackage {
            id: meta.manifest.package.id.clone(),
            version: meta.manifest.package.version.clone(),
            package_id_hex: meta.id.to_hex(),
            payload_root: self.layout.payload(meta.id),
            manifest_path: self.layout.manifest(meta.id),
            publisher_key_hex: hex::encode(meta.publisher()),
            pinned: admission.pinned,
            installed_at,
            last_used: installed_at,
            attested_by: admission.attested_by,
            cli_commands: meta
                .manifest
                .cli
                .as_ref()
                .map(|cli| cli.commands.clone())
                .unwrap_or_default(),
            runtime: meta.manifest.package.runtime.clone().unwrap_or_default(),
            source: admission.source,
            held: admission.held,
            payload_bytes: self.materialised_bytes(meta),
            system: false,
        }
    }

    /// Bytes of `meta`'s materialised payload tree, measured once so that
    /// listing the package later never walks it.
    fn materialised_bytes(&self, meta: &PackageMeta) -> u64 {
        let root = self.layout.payload(meta.id);
        meta.collection
            .entries
            .keys()
            .map(|rel| std::fs::metadata(root.join(rel)).map_or(0, |m| m.len()))
            .fold(0u64, u64::saturating_add)
    }

    pub(crate) fn retire_tree(&self, row: &InstalledPackage) -> Result<(), StoreError> {
        let layout = &self.layout;
        if let Some(id) = layout.materialised_id(&row.payload_root) {
            let Some(taken) = lease::take(layout, id)? else {
                return Ok(());
            };
            if InUse::now().holds(&layout.payload(id)) {
                return Ok(());
            }
            self.discard(&layout.payload(id), id, "discarded-tree")?;
            self.discard(&layout.meta_dir(id), id, "discarded-pkg")?;
            lease::forget(layout, id, taken)?;
        } else if row.payload_root.starts_with(layout.root().join("payloads")) {
            // A tree from before payloads were content addressed.
            remove_tree(&row.payload_root).map_err(crate::io_at("remove", &row.payload_root))?;
            let detached = integrity::detached_record_dir(layout.root(), &row.id);
            remove_tree(&detached).map_err(crate::io_at("remove", &detached))?;
        }
        Ok(())
    }

    /// Uninstall `app_id`. A pinned package is removed only with `force`.
    ///
    /// # Errors
    ///
    /// Returns [`StoreError::NotInstalled`], [`StoreError::Pinned`], or an
    /// I/O, registry or content-store error.
    pub fn remove(&self, app_id: &str, force: bool) -> Result<Removed, StoreError> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let row = Self::remove_row_locked(&mut registry, app_id, force)?;
        registry.save(&self.layout.registry())?;
        self.retire_tree(&row)?;
        let evicted_blobs = self.collect_garbage_locked()?;
        Ok(Removed {
            package: Some(row),
            evicted_blobs,
        })
    }

    /// Drop `app_id`'s row from `registry` (in memory only) and return it.
    /// The caller holds the lock, saves the registry, retires the tree and
    /// collects garbage.
    fn remove_row_locked(
        registry: &mut Registry,
        app_id: &str,
        force: bool,
    ) -> Result<InstalledPackage, StoreError> {
        let row = registry
            .find(app_id)
            .ok_or_else(|| StoreError::NotInstalled(app_id.to_string()))?;
        if row.pinned && !force {
            return Err(StoreError::Pinned(app_id.to_string()));
        }
        registry
            .remove(app_id)
            .ok_or_else(|| StoreError::NotInstalled(app_id.to_string()))
    }

    fn discard(&self, path: &Path, id: PackageId, what: &str) -> Result<(), StoreError> {
        if !std::fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir()) {
            return Ok(());
        }
        let tmp = self.layout.tmp();
        create_shared_dir(&tmp).map_err(crate::io_at("create", &tmp))?;
        let gone = tmp.join(staging_name(id, what));
        std::fs::rename(path, &gone).map_err(crate::io_at("move aside", path))?;
        remove_tree(&gone).map_err(crate::io_at("remove", &gone))?;
        Ok(())
    }

    /// Remove every payload tree and record under `pkgs/` that no registry
    /// row and no image names: left by a crash between a commit and retiring
    /// the replaced tree, or kept by `Self::retire_tree` while a running
    /// app had it mounted or a launch held it. A tree `in_use` holds or a
    /// launch holds stays. Then empty `tmp/` of the staging crashed
    /// installs left.
    ///
    /// Nothing selects such a tree — an install materialises its tree afresh
    /// — and a launch that named one by path takes its lease first, which
    /// this holds while it removes the tree, so the launch finds the tree
    /// whole or gone.
    pub fn collect_orphans(&self, in_use: &InUse) -> Result<Orphans, StoreError> {
        let packages = self.layout.packages();
        if !packages.is_dir() && !self.layout.tmp().is_dir() {
            return Ok(Orphans::default());
        }
        let _lock = self.lock()?;
        let mut out = Orphans {
            staging_bytes: self.sweep_staging_locked(in_use)?,
            ..Orphans::default()
        };
        if !packages.is_dir() {
            return Ok(out);
        }
        let named: BTreeSet<PackageId> = self
            .registry()?
            .entries()
            .iter()
            .filter_map(|row| self.layout.materialised_id(&row.payload_root))
            .collect();
        let mut found = BTreeSet::new();
        for entry in std::fs::read_dir(&packages).map_err(crate::io_at("read", &packages))? {
            let entry = entry.map_err(crate::io_at("read", &packages))?;
            // Only directories directly under `pkgs/`; a link is never followed.
            if !entry
                .file_type()
                .map_err(crate::io_at("read", entry.path()))?
                .is_dir()
            {
                continue;
            }
            let name = entry.file_name();
            if let Some(id) = name
                .to_str()
                .map(|name| name.strip_suffix(".pkg").unwrap_or(name))
                .and_then(crate::layout::parse_id_hex)
            {
                found.insert(id);
            }
        }
        for id in found.difference(&named) {
            let orphan = match crate::image::read_image(&self.layout, *id) {
                Ok(None) | Err(StoreError::CorruptPackage(..)) => true,
                Err(StoreError::Io(error)) => error.kind() == std::io::ErrorKind::NotFound,
                // An image has no row and stays until `remove_image`; a
                // record unreadable for another reason cannot be told apart.
                Ok(Some(_)) | Err(_) => false,
            };
            if !orphan {
                continue;
            }
            let tree = self.layout.payload(*id);
            let Some(taken) = lease::take(&self.layout, *id)? else {
                out.kept_in_use.push(tree);
                continue;
            };
            if in_use.holds(&tree) {
                out.kept_in_use.push(tree);
                continue;
            }
            for (path, what) in [
                (tree, "orphan-tree"),
                (self.layout.meta_dir(*id), "orphan-pkg"),
            ] {
                if !path.is_dir() {
                    continue;
                }
                let bytes = crate::tree_size(&path);
                self.discard(&path, *id, what)?;
                out.removed_bytes = out.removed_bytes.saturating_add(bytes);
                out.removed.push(path);
            }
            lease::forget(&self.layout, *id, taken)?;
        }
        self.forget_idle_leases()?;
        Ok(out)
    }

    fn forget_idle_leases(&self) -> Result<(), StoreError> {
        let leases = self.layout.root().join(crate::layout::LEASES_DIR);
        if !std::fs::symlink_metadata(&leases).is_ok_and(|meta| meta.is_dir()) {
            return Ok(());
        }
        for entry in std::fs::read_dir(&leases).map_err(crate::io_at("read", &leases))? {
            let entry = entry.map_err(crate::io_at("read", &leases))?;
            let Some(id) = entry
                .file_name()
                .to_str()
                .and_then(crate::layout::parse_id_hex)
            else {
                continue;
            };
            if self.layout.payload(id).exists() {
                continue;
            }
            if let Some(taken) = lease::take(&self.layout, id)? {
                lease::forget(&self.layout, id, taken)?;
            }
        }
        Ok(())
    }

    /// Remove what crashed installs left in `tmp/`, returning its bytes.
    /// Every install stages there only while it holds the store lock, which
    /// the caller holds, so all of it is abandoned — except a same-id tree
    /// an install replaced while a launch held it or a running app had it
    /// mounted, which stays until neither does.
    fn sweep_staging_locked(&self, in_use: &InUse) -> Result<u64, StoreError> {
        let tmp = self.layout.tmp();
        if !std::fs::symlink_metadata(&tmp).is_ok_and(|meta| meta.is_dir()) {
            return Ok(0);
        }
        let mut bytes = 0u64;
        for entry in std::fs::read_dir(&tmp).map_err(crate::io_at("read", &tmp))? {
            let entry = entry.map_err(crate::io_at("read", &tmp))?;
            let path = entry.path();
            let replaced = path
                .file_name()
                .and_then(|name| name.to_str())
                .and_then(|name| name.split_once('.'))
                .filter(|(_, rest)| rest.starts_with(RETIRED_TREE))
                .and_then(|(hex, _)| crate::layout::parse_id_hex(hex));
            let taken = match replaced {
                Some(id) => match lease::take(&self.layout, id)? {
                    Some(taken) => Some((id, taken)),
                    None => continue,
                },
                None => None,
            };
            if taken.is_some() && in_use.holds(&path) {
                continue;
            }
            let size = match std::fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_file() => meta.len(),
                _ => crate::tree_size(&path),
            };
            remove_entry(&path).map_err(crate::io_at("remove", &path))?;
            bytes = bytes.saturating_add(size);
            if let Some((id, taken)) = taken
                && !self.layout.payload(id).exists()
            {
                lease::forget(&self.layout, id, taken)?;
            }
        }
        Ok(bytes)
    }

    pub fn set_pinned(&self, app_id: &str, pinned: bool) -> Result<(), StoreError> {
        self.update_row(app_id, |row| row.pinned = pinned)
    }

    /// When `row` was last used, in Unix seconds: the later of the use its
    /// row records (an open) and the use a launch recorded on its tree's
    /// lease (an open, and the close after it; [`lease::last_use`]).
    #[must_use]
    pub fn last_used(&self, row: &InstalledPackage) -> u64 {
        let leased = self
            .layout
            .materialised_id(&row.payload_root)
            .and_then(|id| lease::last_use(&self.layout, id));
        leased.map_or(row.last_used, |at| at.max(row.last_used))
    }

    pub fn mark_used(&self, app_id: &str) -> Result<(), StoreError> {
        let now = unix_now();
        self.update_row(app_id, |row| row.last_used = now)
    }

    pub fn update_row(
        &self,
        app_id: &str,
        change: impl FnOnce(&mut InstalledPackage),
    ) -> Result<(), StoreError> {
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        let row = registry
            .find_mut(app_id)
            .ok_or_else(|| StoreError::NotInstalled(app_id.to_string()))?;
        change(row);
        registry.save(&self.layout.registry())?;
        Ok(())
    }

    /// Evict every stored blob no installed package references. Returns the
    /// number of blobs evicted.
    ///
    /// # Errors
    ///
    /// Returns an error — and evicts nothing — when an installed package's
    /// record cannot be read, since its blobs could not be told apart.
    pub fn collect_garbage(&self) -> Result<usize, StoreError> {
        let _lock = self.lock()?;
        self.collect_garbage_locked()
    }

    /// Every payload blob installed packages reference.
    ///
    /// Reads each record's collection without replaying its signature:
    /// which blobs a package names is bookkeeping, not trust, and the
    /// signature was checked when the package was installed.
    fn referenced_blobs(&self) -> Result<BTreeSet<BlobHash>, StoreError> {
        let mut live = BTreeSet::new();
        for row in self.registry()?.entries() {
            if self.layout.materialised_id(&row.payload_root).is_none() {
                // Not backed by the content store (a tree kept from before
                // it existed); it references nothing here.
                continue;
            }
            let collection = integrity::read_collection(&integrity::record_dir(row))
                .map_err(|error| StoreError::CorruptPackage(row.id.clone(), error.to_string()))?;
            live.extend(collection.entries.values().copied());
        }
        for image in self.images()? {
            live.extend(image.collection.entries.values().copied());
        }
        Ok(live)
    }

    pub(crate) fn collect_garbage_locked(&self) -> Result<usize, StoreError> {
        let live = self.referenced_blobs()?;
        self.collect_modules(&live)?;
        if !self.layout.content().exists() {
            return Ok(0);
        }
        content::session(&self.layout.content(), &self.layout.tmp(), |content| {
            Self::collect_garbage_content(content, &live)
        })
    }

    fn collect_garbage_with_content(&self, content: &Content<'_>) -> Result<usize, StoreError> {
        let live = self.referenced_blobs()?;
        self.collect_modules(&live)?;
        Self::collect_garbage_content(content, &live)
    }

    fn collect_garbage_content(
        content: &Content<'_>,
        live: &BTreeSet<BlobHash>,
    ) -> Result<usize, StoreError> {
        let dead: Vec<BlobHash> = content
            .hashes()?
            .into_iter()
            .filter(|hash| !live.contains(hash))
            .collect();
        content.evict(&dead)?;
        Ok(dead.len())
    }

    /// What each row of `registry` occupies, in one pass: each record's
    /// collection is read without replaying its signature, and each
    /// distinct blob's length is read once from a materialised file.
    fn usage_index(&self, registry: &Registry) -> UsageIndex {
        let mut sizes: BTreeMap<BlobHash, u64> = BTreeMap::new();
        let rows = registry
            .entries()
            .iter()
            .map(|row| {
                let mut usage = UsageRow {
                    id: row.id.clone(),
                    pinned: row.pinned,
                    last_used: self.last_used(row),
                    ..UsageRow::default()
                };
                let Ok(collection) = integrity::read_collection(&integrity::record_dir(row)) else {
                    // No readable record: the tree's bytes cannot be told
                    // apart, so they count as this row's alone.
                    usage.loose_bytes = crate::tree_size(&row.payload_root);
                    return usage;
                };
                for (rel, hash) in &collection.entries {
                    let len = match sizes.get(hash) {
                        Some(len) => *len,
                        None => match std::fs::metadata(row.payload_root.join(rel)) {
                            Ok(meta) => *sizes.entry(*hash).or_insert(meta.len()),
                            Err(_) => 0,
                        },
                    };
                    usage.blobs.push((*hash, len));
                }
                usage
            })
            .collect();
        UsageIndex::new(rows)
    }

    /// Distinct payload bytes each installed package references, and the
    /// total with shared blobs counted once. Bookkeeping only: no record's
    /// signature is replayed here ([`integrity::verify`] does that).
    pub fn disk_usage(&self) -> Result<DiskUsage, StoreError> {
        Ok(self.usage_index(&self.registry()?).disk_usage())
    }

    /// Every payload blob the content store holds, whether or not an
    /// installed package still references it. Small blobs live in the
    /// store's index and large ones in its files, so this is the only way
    /// to see the whole of what it keeps.
    ///
    /// # Errors
    ///
    /// Returns an error when the store's lock cannot be taken or its content
    /// store cannot be read.
    pub fn stored_blobs(&self) -> Result<Vec<BlobHash>, StoreError> {
        let _lock = self.lock()?;
        if !self.layout.content().exists() {
            return Ok(Vec::new());
        }
        #[allow(
            clippy::redundant_closure_for_method_calls,
            reason = "naming the method as a path is not general enough for the session's borrowed lifetime"
        )]
        let blobs = content::session(&self.layout.content(), &self.layout.tmp(), |content| {
            content.hashes()
        })?;
        Ok(blobs)
    }

    /// Evict unpinned packages, least recently used first, until the
    /// store's distinct payload bytes are at most `max_bytes`. `0` disables
    /// the sweep. A package a running app has mounted, or a launch is
    /// opening, is never evicted. Returns the app ids removed.
    ///
    /// The whole sweep runs under the store's lock: usage is measured once,
    /// the evictions are planned from it, the registry is rewritten once and
    /// garbage is collected once.
    pub fn sweep(&self, max_bytes: u64) -> Result<Vec<String>, StoreError> {
        self.sweep_keeping(max_bytes, &[])
    }

    /// Apps open on a tree an update replaced. The row names the new tree,
    /// which no launch holds and no sandbox mounts yet, but the app runs on
    /// the replaced one, whose lease its launch holds until the sandbox exits
    /// (`crate::lease`): every held lease no row names is such a tree, and
    /// its record says whose. Rare, so only those records are read.
    fn open_on_replaced_trees(&self, registry: &Registry) -> BTreeSet<String> {
        let named: BTreeSet<PackageId> = registry
            .entries()
            .iter()
            .filter_map(|row| self.layout.materialised_id(&row.payload_root))
            .collect();
        let Ok(leases) = std::fs::read_dir(self.layout.root().join(crate::layout::LEASES_DIR))
        else {
            return BTreeSet::new();
        };
        leases
            .filter_map(|entry| crate::layout::parse_id_hex(entry.ok()?.file_name().to_str()?))
            .filter(|id| !named.contains(id) && lease::busy(&self.layout, *id).unwrap_or(true))
            .filter_map(|id| {
                let raw = std::fs::read_to_string(self.layout.manifest(id)).ok()?;
                let manifest = tilo_app_package::Manifest::from_toml_str(&raw).ok()?;
                Some(manifest.package.id)
            })
            .collect()
    }

    /// [`Self::sweep`], never evicting the apps `keep` names: what the
    /// change the sweep follows just installed, which the person is about to
    /// open and which no launch holds yet. A store whose kept and pinned
    /// apps alone exceed `max_bytes` stays over it.
    ///
    /// # Errors
    ///
    /// As [`Self::sweep`].
    pub fn sweep_keeping(&self, max_bytes: u64, keep: &[&str]) -> Result<Vec<String>, StoreError> {
        if max_bytes == 0 {
            return Ok(Vec::new());
        }
        let _lock = self.lock()?;
        let mut registry = self.registry()?;
        // Read only when a row would be evicted: a store under its cap
        // never needs the mount table.
        let in_use = InUse::now();
        let mut kept = BTreeSet::new();
        for row in registry.entries() {
            // A lease that cannot be probed counts as held: keeping an app
            // too long costs less than evicting the one being opened.
            let opening = self
                .layout
                .materialised_id(&row.payload_root)
                .is_some_and(|id| lease::busy(&self.layout, id).unwrap_or(true));
            if opening || keep.contains(&row.id.as_str()) {
                kept.insert(row.id.clone());
            }
        }
        kept.extend(self.open_on_replaced_trees(&registry));
        // What the running apps hold is read only for a row that would go.
        let running = |id: &str| {
            registry
                .find(id)
                .is_some_and(|row| in_use.holds(&row.payload_root))
        };
        let plan = plan_eviction(&self.usage_index(&registry), max_bytes, &kept, running);
        if plan.is_empty() {
            return Ok(plan);
        }
        let mut retired = Vec::with_capacity(plan.len());
        for id in &plan {
            retired.push(Self::remove_row_locked(&mut registry, id, false)?);
        }
        registry.save(&self.layout.registry())?;
        for row in &retired {
            self.retire_tree(row)?;
        }
        self.collect_garbage_locked()?;
        Ok(plan)
    }
}

/// One package's share of the store, for accounting.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct UsageRow {
    id: String,
    pinned: bool,
    last_used: u64,
    blobs: Vec<(BlobHash, u64)>,
    /// Bytes that belong to no known blob: the tree of a row whose record
    /// cannot be read. Counted as this row's alone.
    loose_bytes: u64,
}

#[derive(Clone, Debug, Default)]
struct UsageIndex {
    rows: Vec<UsageRow>,
    refcount: BTreeMap<BlobHash, u32>,
    sizes: BTreeMap<BlobHash, u64>,
}

impl UsageIndex {
    fn new(rows: Vec<UsageRow>) -> Self {
        let mut refcount: BTreeMap<BlobHash, u32> = BTreeMap::new();
        let mut sizes = BTreeMap::new();
        for row in &rows {
            let mut seen = BTreeSet::new();
            for (hash, len) in &row.blobs {
                sizes.entry(*hash).or_insert(*len);
                if seen.insert(*hash) {
                    let count = refcount.entry(*hash).or_default();
                    *count = count.saturating_add(1);
                }
            }
        }
        Self {
            rows,
            refcount,
            sizes,
        }
    }

    fn disk_usage(&self) -> DiskUsage {
        let mut usage = DiskUsage::default();
        let mut counted = BTreeSet::new();
        for row in &self.rows {
            let mut own = row.loose_bytes;
            let mut fresh = row.loose_bytes;
            for (hash, len) in &row.blobs {
                own = own.saturating_add(*len);
                if counted.insert(*hash) {
                    fresh = fresh.saturating_add(*len);
                }
            }
            usage.add(row.pinned, own, fresh);
        }
        usage
    }
}

/// The unpinned rows to evict, least recently used first, until the
/// distinct bytes left are at most `max_bytes`. Evicting a row frees its
/// loose bytes and every blob no remaining row references; a blob another
/// row still shares frees nothing. `0` plans nothing.
fn plan_eviction(
    index: &UsageIndex,
    max_bytes: u64,
    kept: &BTreeSet<String>,
    running: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut plan = Vec::new();
    if max_bytes == 0 {
        return plan;
    }
    let mut total = index.disk_usage().total_bytes;
    let mut refcount = index.refcount.clone();
    let mut candidates: Vec<&UsageRow> = index
        .rows
        .iter()
        .filter(|row| !row.pinned && !kept.contains(&row.id))
        .collect();
    candidates.sort_by_key(|row| row.last_used);
    for row in candidates {
        if total <= max_bytes {
            break;
        }
        // Asked only of a row that would go, in least-recently-used order.
        if running(&row.id) {
            continue;
        }
        total = total.saturating_sub(row.loose_bytes);
        let distinct: BTreeSet<BlobHash> = row.blobs.iter().map(|(hash, _)| *hash).collect();
        for hash in distinct {
            let Some(count) = refcount.get_mut(&hash) else {
                continue;
            };
            *count = count.saturating_sub(1);
            if *count == 0 {
                total = total.saturating_sub(index.sizes.get(&hash).copied().unwrap_or(0));
            }
        }
        plan.push(row.id.clone());
    }
    plan
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DiskUsage {
    pub total_bytes: u64,
    pub pinned_bytes: u64,
    pub tried_bytes: u64,
}

impl DiskUsage {
    fn add(&mut self, pinned: bool, own: u64, fresh: u64) {
        self.total_bytes = self.total_bytes.saturating_add(fresh);
        if pinned {
            self.pinned_bytes = self.pinned_bytes.saturating_add(own);
        } else {
            self.tried_bytes = self.tried_bytes.saturating_add(own);
        }
    }
}

impl From<TappError> for StoreError {
    fn from(error: TappError) -> Self {
        Self::Tapp(error.to_string())
    }
}

#[cfg(test)]
mod eviction_plan_tests {
    use super::{BlobHash, UsageIndex, UsageRow, plan_eviction};
    use std::collections::BTreeSet;

    fn blob(seed: u8) -> BlobHash {
        BlobHash::of(&[seed])
    }

    fn none(_: &str) -> bool {
        false
    }

    tilo_test_env::scenario! {
        fn eviction_plans;

        phase plan_eviction_never_picks_a_running_app;
        {
            let index = UsageIndex::new(vec![
                row("so.tilo.running", 1, false, &[(1, 1_000)]),
                row("so.tilo.idle", 5, false, &[(2, 1_000)]),
            ]);
            let running = BTreeSet::from(["so.tilo.running".to_string()]);
            assert_eq!(
                plan_eviction(&index, 1, &BTreeSet::new(), |id| running.contains(id)),
                vec!["so.tilo.idle"],
                "the least recently used app is running, so it stays over the cap"
            );
            assert_eq!(
                plan_eviction(&index, 1, &running, |id| {
                    assert_ne!(id, "so.tilo.running", "a kept app is not asked about");
                    false
                }),
                vec!["so.tilo.idle"],
                "a kept app stays without asking whether it runs"
            );
        }

        phase a_row_without_a_record_frees_its_whole_tree;
        {
            // The LRU order, shared-blob accounting and pinned protection are
            // exercised through a real sweep in `tests/install.rs`.
            let mut loose = row("so.tilo.legacy", 20, false, &[]);
            loose.loose_bytes = 50;
            let index = UsageIndex::new(vec![
                row("so.tilo.newest", 30, false, &[(1, 100)]),
                row("so.tilo.oldest", 10, false, &[(2, 100)]),
                loose,
            ]);
            assert_eq!(index.disk_usage().total_bytes, 250);
            assert_eq!(
                plan_eviction(&index, 100, &BTreeSet::new(), none),
                vec!["so.tilo.oldest", "so.tilo.legacy"],
                "a row without a record frees its whole tree"
            );
            assert_eq!(
                plan_eviction(&index, 1, &BTreeSet::new(), none),
                vec!["so.tilo.oldest", "so.tilo.legacy", "so.tilo.newest"]
            );
        }
    }

    fn row(id: &str, last_used: u64, pinned: bool, blobs: &[(u8, u64)]) -> UsageRow {
        UsageRow {
            id: id.into(),
            pinned,
            last_used,
            blobs: blobs
                .iter()
                .map(|(seed, len)| (blob(*seed), *len))
                .collect(),
            loose_bytes: 0,
        }
    }
}

#[cfg(test)]
mod image_build_tests {
    use super::image_install_time;

    #[test]
    fn image_install_timestamp_is_fixed_without_changing_user_installs() {
        assert_eq!(
            image_install_time(true, Some("1790502039"), 17).unwrap(),
            1_790_502_039
        );
        assert_eq!(
            image_install_time(true, Some("1790502039"), 99).unwrap(),
            1_790_502_039
        );
        assert_eq!(
            image_install_time(false, Some("1790502039"), 17).unwrap(),
            17
        );
        assert!(image_install_time(true, None, 17).is_err());
        assert!(image_install_time(true, Some("invalid"), 17).is_err());
    }
}

fn close_install_result(
    installed: Option<&Installed>,
    closed: Result<(), StoreError>,
) -> Result<(), StoreError> {
    closed.map_err(|source| match installed {
        Some(installed) => StoreError::CommittedSelection {
            id: installed.package.id.clone(),
            version: installed.package.version.clone(),
            root: installed.package.package_id_hex.clone(),
            source: Box::new(source),
        },
        None => source,
    })
}

#[cfg(test)]
mod install_session_tests {
    use super::{Admission, PackageStore, StoreError, close_install_result};
    use crate::content;
    use tilo_app_package::{Manifest, SigningIdentity, pack};

    fn archive(version: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let identity = SigningIdentity::generate();
        let payload = tempfile::tempdir()?;
        std::fs::create_dir(payload.path().join("bin"))?;
        std::fs::write(payload.path().join("bin/app"), vec![42; 300_000])?;
        let manifest = Manifest::from_toml_str(&format!(
            r#"
[package]
id = "so.tilo.flush-test"
version = "{version}"
kind = "app"
[publisher]
identity = "ed25519:{}"
signature = ""
[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"
[sandbox.net]
mode = "off"
[entrypoint]
bin = "bin/app"
type = "gui"
"#,
            hex::encode(identity.public_key_bytes())
        ))?;
        let packed = pack(payload.path(), &manifest, &identity)?;
        Ok(tilo_app_package::tapp::to_bytes(
            &packed.meta,
            Some(&packed),
        )?)
    }

    tilo_test_env::scenario! {
        fn install_sessions_commit_or_keep_the_selection;

        phase precommit_flush_failure_preserves_selection_and_reopenable_payload;
        {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let root = tempfile::tempdir()?;
                let store = PackageStore::at(root.path());
                let first = archive("1.0.0")?;
                let selected = store.install(
                    first.as_slice(),
                    |_| {
                        Ok(Admission {
                            pinned: true,
                            ..Admission::default()
                        })
                    },
                    None,
                )?;
                let before = std::fs::read(store.layout().registry())?;
                let replacement = archive("2.0.0")?;
                let mut barrier_reached = false;
                let result = store.install_with_flush(
                    replacement.as_slice(),
                    |_| Ok(Admission::default()),
                    None,
                    |content| {
                        barrier_reached = true;
                        assert_eq!(std::fs::read(store.layout().registry())?, before);
                        content::flush(content)?;
                        Err(StoreError::Content(
                            "injected precommit flush failure".into(),
                        ))
                    },
                );
                assert!(barrier_reached);
                assert!(
                    matches!(result, Err(StoreError::Content(reason)) if reason == "injected precommit flush failure")
                );
                assert_eq!(std::fs::read(store.layout().registry())?, before);
                drop(store);
                let reopened = PackageStore::at(root.path());
                let registry = reopened.registry()?;
                let row = registry
                    .find("so.tilo.flush-test")
                    .ok_or("selection disappeared")?;
                assert_eq!(row.package_id(), selected.package.package_id());
                assert_eq!(row.version, "1.0.0");
                assert!(row.pinned);
                assert!(crate::integrity::verify(row, &row.payload_root)?.is_intact());
                let installed =
                    reopened.install(replacement.as_slice(), |_| Ok(Admission::default()), None)?;
                assert_eq!(installed.package.version, "2.0.0");
                assert!(installed.package.pinned);
                assert!(
                    crate::integrity::verify(&installed.package, &installed.package.payload_root)?
                        .is_intact()
                );
                // A fresh session must see the durable content, not only its previous
                // runtime's cache. An identical reinstall uses all existing blobs.
                let repeated = PackageStore::at(root.path()).install(
                    replacement.as_slice(),
                    |_| Ok(Admission::default()),
                    None,
                )?;
                assert_eq!(repeated.blobs_already_stored, repeated.blobs);
                assert!(
                    crate::integrity::verify(&repeated.package, &repeated.package.payload_root)?
                        .is_intact()
                );
                Ok(())
            })();
            assert!(result.is_ok(), "{result:?}");
        }

        phase installing_a_package_syncs_its_blobs_once;
        {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let identity = SigningIdentity::generate();
                let payload = tempfile::tempdir()?;
                std::fs::create_dir(payload.path().join("bin"))?;
                std::fs::write(payload.path().join("bin/app"), vec![7; 4096])?;
                std::fs::create_dir(payload.path().join("share"))?;
                for index in 0..40_u32 {
                    std::fs::write(
                        payload.path().join(format!("share/{index}.txt")),
                        format!("file {index}").repeat(64),
                    )?;
                }
                let manifest = Manifest::from_toml_str(&format!(
                    r#"
[package]
id = "so.tilo.sync-test"
version = "1.0.0"
kind = "app"
[publisher]
identity = "ed25519:{}"
signature = ""
[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"
[sandbox.net]
mode = "off"
[entrypoint]
bin = "bin/app"
type = "gui"
"#,
                    hex::encode(identity.public_key_bytes())
                ))?;
                let packed = pack(payload.path(), &manifest, &identity)?;
                let archive = tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed))?;
                let root = tempfile::tempdir()?;
                let store = PackageStore::at(root.path());
                let mut syncs = None;
                let installed = store.install_with_flush(
                    archive.as_slice(),
                    |_| Ok(Admission::default()),
                    None,
                    |content| {
                        syncs = Some(content.write_syncs());
                        content::flush(content)
                    },
                )?;
                assert_eq!(installed.blobs, 41);
                assert_eq!(installed.blobs_already_stored, 0);
                assert_eq!(syncs, Some(1), "blob writes before the commit");
                Ok(())
            })();
            assert!(result.is_ok(), "{result:?}");
        }

        phase postcommit_gc_failure_keeps_committed_selection;
        {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let root = tempfile::tempdir()?;
                let store = PackageStore::at(root.path());
                let first = archive("1.0.0")?;
                let selected = store.install(first.as_slice(), |_| Ok(Admission::default()), None)?;
                std::fs::remove_file(
                    store
                        .layout()
                        .meta_dir(selected.package.package_id().ok_or("missing id")?)
                        .join(crate::layout::COLLECTION_FILE),
                )?;
                let replacement = archive("2.0.0")?;
                // Keep an additional registry row referencing the corrupt old record,
                // so GC must reject it even after the replacement retires that tree.
                let mut registry = store.registry()?;
                let mut corrupt = selected.package;
                corrupt.id = "so.tilo.corrupt-record".into();
                registry.upsert(corrupt);
                registry.save(&store.layout().registry())?;
                let result = store.install_with_flush(
                    replacement.as_slice(),
                    |_| Ok(Admission::default()),
                    None,
                    content::flush,
                );
                assert!(
                    matches!(result, Err(StoreError::CorruptPackage(id, _)) if id == "so.tilo.corrupt-record")
                );
                let reopened = PackageStore::at(root.path());
                let registry = reopened.registry()?;
                let row = registry
                    .find("so.tilo.flush-test")
                    .ok_or("committed selection disappeared")?;
                assert_eq!(row.version, "2.0.0");
                assert!(crate::integrity::verify(row, &row.payload_root)?.is_intact());
                Ok(())
            })();
            assert!(result.is_ok(), "{result:?}");
        }

        phase final_close_failure_reports_the_committed_selection;
        {
            let result = (|| -> Result<(), Box<dyn std::error::Error>> {
                let root = tempfile::tempdir()?;
                let store = PackageStore::at(root.path());
                let tapp = archive("1.0.0")?;
                let mut actual_close_completed = false;
                let result = store.install_with_hooks(
                    tapp.as_slice(),
                    |_| Ok(Admission::default()),
                    None,
                    content::flush,
                    |installed, closed| {
                        assert!(
                            closed.is_ok(),
                            "actual store.close must run before fault injection"
                        );
                        actual_close_completed = true;
                        close_install_result(
                            installed,
                            Err(StoreError::Content("injected close RPC failure".into())),
                        )
                    },
                );
                assert!(actual_close_completed);
                drop(store);
                let reopened = PackageStore::at(root.path());
                let registry = reopened.registry()?;
                let row = registry
                    .find("so.tilo.flush-test")
                    .ok_or("committed selection disappeared")?;
                assert!(crate::integrity::verify(row, &row.payload_root)?.is_intact());
                let Err(error) = result else {
                    panic!("a final close error must be returned");
                };
                let message = error.to_string();
                assert!(message.contains(&row.id));
                assert!(message.contains(&row.version));
                assert!(message.contains(&row.package_id_hex));
                assert!(message.contains("selected"));
                assert!(message.contains("injected close RPC failure"));
                match error {
                    StoreError::CommittedSelection {
                        id,
                        version,
                        root,
                        source,
                    } => {
                        assert_eq!(id, row.id);
                        assert_eq!(version, row.version);
                        assert_eq!(root, row.package_id_hex);
                        assert!(
                            matches!(*source, StoreError::Content(reason) if reason == "injected close RPC failure")
                        );
                    }
                    other => panic!("missing committed selection context: {other}"),
                }
                Ok(())
            })();
            assert!(result.is_ok(), "{result:?}");
        }
    }

    /// A device's daemon launches an app through a sandbox that serves the device as another
    /// account, so the store it reads has to be traversable by one: the installer makes its
    /// directories explicitly (0755) instead of leaving them to the umask it ran under, while the
    /// payload's files stay read-only (0444, or 0555 where one runs) as every install leaves them.
    #[cfg(unix)]
    #[test]
    fn an_installed_store_is_traversable_by_every_account() {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = |path: &std::path::Path| {
            std::fs::metadata(path)
                .expect("the installed tree")
                .permissions()
                .mode()
                & 0o777
        };
        let root = tempfile::tempdir().unwrap();
        let store = PackageStore::at(root.path());
        let installed = store
            .install(
                archive("1.0.0").unwrap().as_slice(),
                |_| Ok(Admission::default()),
                None,
            )
            .expect("the package installs");
        let payload = &installed.package.payload_root;
        assert_eq!(mode(root.path()), 0o755, "the store's root");
        assert_eq!(mode(&store.layout().packages()), 0o755, "the store's pkgs");
        assert_eq!(mode(payload), 0o755, "the package's payload");
        assert_eq!(
            mode(&payload.join("bin")),
            0o755,
            "a directory of the payload"
        );
        let file = payload.join("bin/app");
        assert_eq!(
            mode(&file) & 0o444,
            0o444,
            "the payload's files are readable to the sandbox that runs them"
        );
    }
}
