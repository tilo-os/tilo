//! The app surfaces this host decides received changes against, kept with the
//! workspace's content.
//!
//! A change's op names the content hash of its app's compiled surface, and the
//! change is decided against that version's surface, whoever ran it. A host
//! has the surfaces of the apps it runs in its own process; every other one is
//! content of the workspace, kept under its state directory by hash, which the
//! host asks its members for when a change names one it lacks
//! ([`crate::workspaces`]). What arrives stays, whichever version of the app it
//! is: members read a record started by an older version with that version's
//! surface
//! ([`Workspaces::content_answer`](crate::workspaces::Workspaces::content_answer)),
//! and a registry is nowhere on that path — it serves installs, never history.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tilo_lock::MutexRecover as _;

/// How many surfaces one host keeps. A surface is a few kilobytes, and a host
/// that met more versions than this asks for the rest again rather than keep
/// an unbounded map.
const MAX_SURFACES: usize = 4096;

/// The surfaces this host has, by BLAKE3 hash: what it runs an app with, and
/// what the workspace gave it.
struct Surfaces {
    dir: PathBuf,
    bytes: Mutex<HashMap<[u8; 32], Vec<u8>>>,
}

/// This process's surfaces, once [`keep_in`] made them.
static SURFACES: Mutex<Option<Arc<Surfaces>>> = Mutex::new(None);

fn installed() -> Option<Arc<Surfaces>> {
    SURFACES.lock_recover().clone()
}

/// The surface `hash` of `app` when it is the one this host runs `app`
/// with.
#[cfg(feature = "agents")]
pub fn surface_of(app: &str, hash: &str) -> Option<Vec<u8>> {
    let carried = collab_types::app_surface::hash_of(app)?;
    (hex::encode(carried) == hash)
        .then(|| collab_types::app_surface::bytes_of(app).map(<[u8]>::to_vec))
        .flatten()
}

/// A host that runs no app in its own process runs the surface of none.
#[cfg(not(feature = "agents"))]
pub const fn surface_of(_: &str, _: &str) -> Option<Vec<u8>> {
    None
}

/// The bytes of the surface `hash` of `app` this host decides its changes
/// with: the one it runs the app with, or one the workspace gave it. The
/// first is put in the content store here, so a host that runs a later version
/// of the app still reads what was written with this one. An installed one is read too.
pub fn kept(app: &str, hash: &str) -> Option<Vec<u8>> {
    if let Some(bytes) = surface_of(app, hash) {
        keep(hash, &bytes);
        return Some(bytes);
    }
    read(hash).or_else(|| installed_surface(hash))
}

/// The signed surface of an app this device installed whose address is `hash`, read from the
/// package store the device keeps. A package another process installed while this daemon ran is
/// one this daemon never named: every change of that app would wait for a surface no one brings.
///
/// Every content a device reads may be an app's own code, so this is asked for nearly every hash
/// and answers from [`InstalledIndex`], kept as packages install and uninstall, rather than from a
/// walk of the installed packages.
pub fn installed_surface(hash: &str) -> Option<Vec<u8>> {
    let catalog = package_store::Catalog::from_env().ok()?;
    let package = InstalledIndex::of(&catalog)?.get(hash)?;
    package_store::integrity::signed_surface(&package)
        .filter(|surface| blake3::hash(surface).to_hex().as_str() == hash)
}

/// The installed packages by the address of the surface each signs: what [`installed_surface`]
/// looks a hash up in, read again when a package store's registry changes (an install or an
/// uninstall, by this process or another).
struct InstalledIndex {
    /// The registries the index was read from, as they were then.
    registries: Vec<Registry>,
    by_surface: HashMap<String, package_store::InstalledPackage>,
}

/// A package store's registry, as far as telling it changed: its path, and its file, size and
/// last write when it exists. A registry is saved whole into a new file, so a save within the
/// clock's resolution still names another file.
#[derive(PartialEq, Eq)]
struct Registry(PathBuf, Option<(u64, u64, std::time::SystemTime)>);

impl Registry {
    fn at(path: PathBuf) -> Self {
        let written = std::fs::metadata(&path).ok().and_then(|meta| {
            #[cfg(unix)]
            let file = std::os::unix::fs::MetadataExt::ino(&meta);
            #[cfg(not(unix))]
            let file = 0;
            Some((file, meta.len(), meta.modified().ok()?))
        });
        Self(path, written)
    }
}

/// The index of the package stores last read, read again when their registries changed.
static INSTALLED_INDEX: Mutex<Option<Arc<InstalledIndex>>> = Mutex::new(None);

impl InstalledIndex {
    /// The index of `catalog`'s stores as they are now.
    fn of(catalog: &package_store::Catalog) -> Option<Arc<Self>> {
        let registries: Vec<Registry> = std::iter::once(catalog.user().registry())
            .chain(
                catalog
                    .system()
                    .map(|system| system.data_dir.join(package_store::layout::REGISTRY_FILE)),
            )
            .map(Registry::at)
            .collect();
        if let Some(index) = INSTALLED_INDEX.lock_recover().as_ref()
            && index.registries == registries
        {
            return Some(Arc::clone(index));
        }
        // Read outside the lock: a read of the index as it stands never waits on a walk of the
        // packages.
        let by_surface = catalog
            .list()
            .ok()?
            .into_iter()
            .filter_map(|package| {
                let surface = package_store::integrity::signed_surface(&package)?;
                Some((blake3::hash(&surface).to_hex().to_string(), package))
            })
            .collect();
        let index = Arc::new(Self {
            registries,
            by_surface,
        });
        *INSTALLED_INDEX.lock_recover() = Some(Arc::clone(&index));
        Some(index)
    }

    fn get(&self, hash: &str) -> Option<package_store::InstalledPackage> {
        self.by_surface.get(hash).cloned()
    }
}

/// The bytes of the surface `hash` this host keeps, checked against the
/// address they are kept under.
pub fn read(hash: &str) -> Option<Vec<u8>> {
    let hash = address(hash)?;
    let surfaces = installed()?;
    if let Some(bytes) = surfaces.bytes.lock_recover().get(&hash) {
        return Some(bytes.clone());
    }
    // The content store is the workspace's, not this process's memory: a surface
    // another start kept is read here, and kept for the rest of this one.
    let bytes = std::fs::read(surfaces.dir.join(hex::encode(hash))).ok()?;
    (blake3::hash(&bytes).as_bytes() == &hash).then(|| {
        let mut known = surfaces.bytes.lock_recover();
        if known.len() < MAX_SURFACES {
            known.insert(hash, bytes.clone());
        }
        bytes
    })
}

/// Whether this host keeps the surface `hash`.
pub(crate) fn holds(hash: &str) -> bool {
    address(hash).is_some_and(|hash| {
        installed().is_some_and(|surfaces| surfaces.bytes.lock_recover().contains_key(&hash))
            || read(&hex::encode(hash)).is_some()
    })
}

/// Keep `bytes` as the surface `hash`: whether they were new to the content store and
/// hash to the address they came under. A surface that arrived is one this
/// host can decide the changes it held for
/// ([`arrivals`]).
pub(crate) fn keep(hash: &str, bytes: &[u8]) -> bool {
    let Some(hash) = address(hash) else {
        return false;
    };
    if blake3::hash(bytes).as_bytes() != &hash {
        return false;
    }
    let Some(surfaces) = installed() else {
        return false;
    };
    {
        let mut known = surfaces.bytes.lock_recover();
        if known.contains_key(&hash) || known.len() >= MAX_SURFACES {
            return false;
        }
        known.insert(hash, bytes.to_vec());
    }
    // Written beside the workspace's state, as the content it is: a start
    // after this one reads it there rather than asking for it again.
    if let Err(error) = write(&surfaces.dir, &hex::encode(hash), bytes) {
        tracing::warn!(%error, "a surface could not be written to the content content store");
    }
    arrived();
    true
}

/// Write `bytes` as `name` under `dir`, whole or not at all.
fn write(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<()> {
    tilo_files::native::atomic::write_creating_parent(&dir.join(name), bytes)
}

/// The [u8; 32] address `hash` names, when it names one.
pub(crate) fn address(hash: &str) -> Option<[u8; 32]> {
    tilo_failure::ignored!(
        "a hash that is not one names no surface this host keeps",
        hex::decode(hash)
            .ok()
            .and_then(|bytes| <[u8; 32]>::try_from(bytes).ok())
    )
}

/// The surfaces this build publishes for the versions of the built-in apps it
/// does not run itself: one compiled surface per version of an app, laid out by
/// the image's build beside its programs (`TILO_SURFACES` names another).
const BUILT_SURFACES: &str = "/usr/local/share/tilo/surfaces";

/// Publish the compiled surfaces this build carries into the content store
/// `dir`, in the form and by the address their changes name: a change naming
/// one of them is decided here even when no member still has that version.
/// Files already in the content store are left as they are, so a start
/// publishes once.
fn publish_built(dir: &Path) {
    let built = std::env::var_os("TILO_SURFACES")
        .map_or_else(|| PathBuf::from(BUILT_SURFACES), PathBuf::from);
    publish_from(&built, dir);
}

/// [`publish_built`] for the surfaces under `built`.
fn publish_from(built: &Path, dir: &Path) {
    let Ok(entries) = std::fs::read_dir(built) else {
        return;
    };
    let (mut published, mut already) = (0u64, 0u64);
    for entry in entries.flatten() {
        let Ok(bytes) = std::fs::read(entry.path()) else {
            continue;
        };
        let Ok(_) = collab_types::surface::SurfaceFile::compiled(&bytes) else {
            tracing::warn!(
                file = %entry.path().display(),
                "a surface this build carries is not the compiled form; it is not published"
            );
            continue;
        };
        let hash = hex::encode(blake3::hash(&bytes).as_bytes());
        if dir.join(&hash).exists() {
            already = already.saturating_add(1);
            continue;
        }
        match write(dir, &hash, &bytes) {
            Ok(()) => published = published.saturating_add(1),
            Err(error) => {
                tracing::warn!(%error, %hash, "a surface this build carries was not published");
            }
        }
    }
    if published > 0 {
        tracing::info!(
            published,
            already,
            "the surfaces this build carries are in the content content store"
        );
    }
}

/// Keep the surfaces this host meets under `dir`, its content store for them: the ones this build
/// carries and each one a member answers with, which decide the writes that name them ([`read`]).
/// Called as the workspace service opens; a host that keeps none refuses what it does not run.
pub fn keep_in(dir: &Path) {
    publish_built(dir);
    let known = std::fs::read_dir(dir)
        .map(|entries| entries.flatten().collect::<Vec<_>>())
        .unwrap_or_default()
        .into_iter()
        .filter_map(|entry| {
            let hash = address(entry.file_name().to_str()?)?;
            let bytes = std::fs::read(entry.path()).ok()?;
            (blake3::hash(&bytes).as_bytes() == &hash).then_some((hash, bytes))
        })
        .take(MAX_SURFACES)
        .collect();
    *SURFACES.lock_recover() = Some(Arc::new(Surfaces {
        dir: dir.to_path_buf(),
        bytes: Mutex::new(known),
    }));
}

/// How many app surfaces arrived here since the process started.
fn arrival_count() -> &'static tokio::sync::watch::Sender<u64> {
    static ARRIVALS: std::sync::OnceLock<tokio::sync::watch::Sender<u64>> =
        std::sync::OnceLock::new();
    ARRIVALS.get_or_init(|| tokio::sync::watch::channel(0).0)
}

/// Changes each time an app surface arrives here: a change held for it can
/// be decided now. Every copy of a workspace held here replays what it retains then
/// ([`crate::workspaces::Workspaces`]), so a held change is never let go for good.
pub(crate) fn arrivals() -> tokio::sync::watch::Receiver<u64> {
    arrival_count().subscribe()
}

/// Tell whoever follows [`arrivals`] that an app surface arrived.
pub(crate) fn arrived() {
    arrival_count().send_modify(|count| *count = count.wrapping_add(1));
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        reason = "in a test these are the assertion, not a hazard"
    )]

    use super::publish_from;

    /// What the image's build laid out: one file per version of the apps'
    /// `surface.toml`, named for the app and the commit, and the same version
    /// twice when two apps shared it.
    #[test]
    fn the_surfaces_a_build_carries_are_published_by_hash_once() {
        let scratch = tempfile::tempdir().unwrap();
        let built = scratch.path().join("built");
        let content_store = scratch.path().join("surfaces");
        std::fs::create_dir_all(&built).unwrap();
        let old = tilo_surface_compile::compile(
            "[[resources]]\nkind = \"chat.workspace\"\nlabel = \"Chat\"\nversion = 1\n",
        )
        .unwrap();
        let older = tilo_surface_compile::compile(
            "[[resources]]\nkind = \"chat.workspace\"\nlabel = \"Chat\"\nversion = 2\n",
        )
        .unwrap();
        std::fs::write(built.join("chat.9102a1.json"), &old).unwrap();
        std::fs::write(built.join("chat.4c1e77.json"), &older).unwrap();
        std::fs::write(built.join("slides.9102a1.json"), &old).unwrap();

        publish_from(&built, &content_store);

        for (version, bytes) in [("chat v1", old.as_bytes()), ("chat v2", older.as_bytes())] {
            let hash = hex::encode(blake3::hash(bytes).as_bytes());
            assert_eq!(
                std::fs::read(content_store.join(&hash)).unwrap(),
                bytes,
                "{version} is in the content store, by the hash its changes name"
            );
        }
        assert_eq!(
            std::fs::read_dir(&content_store).unwrap().count(),
            2,
            "one form per version, not per file"
        );

        // A start after this one publishes nothing new.
        let path = content_store.join(hex::encode(blake3::hash(old.as_bytes()).as_bytes()));
        let kept = std::fs::metadata(&path).unwrap().modified().unwrap();
        publish_from(&built, &content_store);
        assert_eq!(std::fs::read_dir(&content_store).unwrap().count(), 2);
        assert_eq!(std::fs::metadata(&path).unwrap().modified().unwrap(), kept);
    }
}
