use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use cosmic_text::{FontSystem, fontdb};
#[cfg(test)]
use tilo_font_catalog::MANIFEST;
use tilo_font_catalog::{Asset, Face, Manifest, Scope};
use tilo_lock::MutexRecover as _;

/// The verified catalog materialized for this source build.
pub use tilo_font_catalog::checkout_root;

#[cfg(all(target_os = "android", feature = "native"))]
mod android;
mod faces;
mod fallback;
pub(crate) mod index;
pub(crate) mod matched;
pub(crate) mod optical;
#[cfg(test)]
mod tests;

#[cfg(all(target_os = "android", feature = "native"))]
pub(crate) use android::android_font_system;

/// What a process does when no root in [`catalog_roots`] has a catalog it
/// accepts: say so in the log, and, where the run was promised one
/// (`TILO_REQUIRE_FONTS=1`, [`tilo_process::environment::RunnerDiagnostics::fonts_required`]),
/// stop. Text falls back to the host's faces either way, which is nearly right
/// and wrong in a way only a review of the picture notices — so a run that was
/// promised the catalog fails here, naming where a catalog comes from.
#[allow(
    clippy::panic,
    reason = "a run promised the product's font catalog: a frame set in the host's faces is not \
              evidence about this product, so the process stops rather than drawing one"
)]
fn no_catalog(errors: &[FontCatalogError]) {
    tracing::error!(?errors, "Tilo font catalog unavailable");
    if !tilo_process::environment::environment()
        .diagnostics
        .fonts_required
    {
        return;
    }
    #[cfg(feature = "native")]
    let why = catalog_missing_message();
    #[cfg(not(feature = "native"))]
    let why = "no font catalog for this build, which TILO_REQUIRE_FONTS promises every process \
               that sets text. A binary built on another machine names that machine's checkout, \
               so it finds none of this one's."
        .to_owned();
    panic!("{why}");
}

/// The product catalog with the system's fonts behind it, for every process
/// that is not handed a host font database or Android catalog. The
/// catalog is listed and the system fonts discovered once per process; each
/// renderer gets its copy of the database, so its shaping caches stay its
/// own while font bytes and discovery are shared. `None` when no root in
/// [`catalog_roots`] has a catalog this build accepts.
///
/// The catalog's faces come from the manifest compiled in, and the system's
/// from the record the last launch made ([`index`]) when the system's fonts are
/// unchanged, so a launch parses no font and reads none whole. Every font file
/// is mapped before the database is handed out ([`mapped`]), so shaping never
/// opens a file; a face's bytes are read when text first needs it.
#[cfg(not(test))]
pub(crate) fn bundled_font_system(locale: String) -> Option<FontSystem> {
    // A test binary of another crate links this one without `cfg(test)`: its text is set in the
    // pinned catalog, built and mapped once per process as the product's is.
    let fixtures = cfg!(feature = "test-support");
    static DATABASE: OnceLock<Option<fontdb::Database>> = OnceLock::new();
    let database = DATABASE.get_or_init(|| {
        let font_system = if fixtures {
            fixture_font_system()
        } else {
            let recorded = index::location();
            let held = std::cell::Cell::new(false);
            let discover = |db: &mut fontdb::Database| {
                held.set(index::add_recorded_fonts(recorded.as_deref(), db));
            };
            let font_system = match load_first_catalog(&catalog_roots(), &locale, discover) {
                Ok(font_system) => font_system,
                Err(errors) => {
                    no_catalog(&errors);
                    return None;
                }
            };
            if held.get() {
                // Nothing to find this launch: a deferral has nothing to start.
                FIND_DEFERRED.store(false, std::sync::atomic::Ordering::Relaxed);
            } else if !FIND_DEFERRED.load(std::sync::atomic::Ordering::Relaxed) {
                // Finding the system's fonts parses every face it has: text is set in the
                // catalog's faces meanwhile, and the font systems made once they are found have
                // both. A window's process defers it past its first frame
                // (`defer_system_font_find_until_first_frame`).
                find_system_fonts_in_background(locale.clone());
            }
            font_system
        };
        Some(tilo_startup_metrics::span("font-files-map", || {
            mapped(font_system.db())
        }))
    });
    FOUND
        .get()
        .or(database.as_ref())
        .map(|db| system_over(locale, db.clone()))
}

/// The catalog's faces and the system's, once a launch with no saved list of the system's fonts
/// has found them.
#[cfg(not(test))]
static FOUND: OnceLock<fontdb::Database> = OnceLock::new();

/// Whether this process asked for the system's fonts to be found after its first frame.
#[cfg(not(test))]
static FIND_DEFERRED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Whether one launch started finding the system's fonts, so a deferral and the first use of a
/// font system after it cannot run the scan twice.
#[cfg(not(test))]
static FINDING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Do not find the system's fonts while this process draws its first frame: finding them parses
/// every installed face, seconds of cold disk the window's first frame must never wait on. The
/// catalog's faces set text until [`find_system_fonts_after_first_frame`] starts it.
///
/// A process that draws no window, and so calls neither, finds them as it always did.
#[cfg(not(test))]
pub fn defer_system_font_find_until_first_frame() {
    // A test-support build sets text in the fixture catalog and finds no system fonts.
    if cfg!(feature = "test-support") {
        return;
    }
    FIND_DEFERRED.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// Find the system's fonts now, undoing a deferral: what a process that draws no window does,
/// since no first frame of its own will come to start it. A find already started is not repeated.
#[cfg(not(test))]
pub fn find_system_fonts_now() {
    if cfg!(feature = "test-support") {
        return;
    }
    FIND_DEFERRED.store(false, std::sync::atomic::Ordering::Relaxed);
    find_system_fonts_in_background(crate::i18n::I18nManager::current_locale());
}

/// Start the find [`defer_system_font_find_until_first_frame`] deferred, on a background thread:
/// the window has shown its first frame, and the font systems made after this one hold both the
/// catalog's faces and the system's. Finding them again is not repeated.
#[cfg(not(test))]
pub fn find_system_fonts_after_first_frame() {
    if cfg!(feature = "test-support") {
        return;
    }
    if !FIND_DEFERRED.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    find_system_fonts_in_background(crate::i18n::I18nManager::current_locale());
}

/// Find the system's fonts on a background thread, once per process, and build the database text
/// is set from afterwards with the catalog's faces and the system's.
#[cfg(not(test))]
fn find_system_fonts_in_background(locale: String) {
    if FINDING.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let find = move || {
        let recorded = index::location();
        let system = index::find_system_fonts(recorded.as_deref());
        let discover = |db: &mut fontdb::Database| index::add_faces(&system, db);
        if let Ok(font_system) = load_first_catalog(&catalog_roots(), &locale, discover) {
            let _ = FOUND.set(mapped(font_system.db()));
        }
    };
    if crate::background::Background::current()
        .spawn("font-find", find)
        .is_err()
    {
        FINDING.store(false, std::sync::atomic::Ordering::Relaxed);
        tracing::warn!("the system's fonts are not found this launch");
    }
}

/// Hold the product's catalog alone for every font system this process makes from now on: no
/// face of the machine's own, and no find started after it.
///
/// Finding the machine's fonts runs in the background, and every font system made once it lands
/// holds those faces beside the catalog's. A program that lays windows out in parallel would
/// then set some windows' text in the catalog's faces and others' in the catalog's and the
/// machine's, depending on when each worker made its renderer, and two machines carry different
/// fonts: the same sources would lay out a pixel or two apart and report different findings. A
/// run that compares layouts settles the fonts once, in the catalog alone, before its first
/// window, so every renderer it makes and every machine it runs on sets text the same.
#[cfg(not(test))]
#[must_use]
pub fn settle_catalog_fonts() -> bool {
    if cfg!(feature = "test-support") || FOUND.get().is_some() {
        return true;
    }
    // The find that would add the machine's faces makes no font system after this one.
    FINDING.store(true, std::sync::atomic::Ordering::Relaxed);
    FIND_DEFERRED.store(false, std::sync::atomic::Ordering::Relaxed);
    let locale = crate::i18n::I18nManager::current_locale();
    match load_first_catalog(&catalog_roots(), &locale, |_| {}) {
        Ok(font_system) => {
            let _ = FOUND.set(mapped(font_system.db()));
            true
        }
        Err(errors) => {
            no_catalog(&errors);
            false
        }
    }
}

#[cfg_attr(
    test,
    allow(dead_code, reason = "unit tests build the fixture font system instead")
)]
pub(crate) fn catalog_in_memory(locale: &str) -> Option<FontSystem> {
    let (locale, loaded) = match load_first_catalog(&catalog_roots(), locale, |_| {}) {
        Ok(loaded) => loaded,
        Err(errors) => {
            no_catalog(&errors);
            return None;
        }
    }
    .into_locale_and_db();
    let mut held = fontdb::Database::new();
    let mut read = HashSet::new();
    for face in loaded.faces() {
        let (fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _)) = &face.source
        else {
            continue;
        };
        if read.insert(path.clone()) {
            // Mapped rather than copied: every confined process holding the
            // catalog shares its pages, and the mapping outlives the
            // filesystem access the process gives up. Read whole where it
            // cannot be mapped.
            let bytes: Arc<dyn AsRef<[u8]> + Send + Sync> =
                if let Ok(map) = tilo_files::native::mapped::MappedFile::open(path) {
                    Arc::new(map)
                } else {
                    let (dir, name) = tilo_files::file_at(path).ok()?;
                    Arc::new(tilo_files::blocking::read(&dir, &name).ok()?)
                };
            held.load_font_source(fontdb::Source::Binary(bytes));
        }
    }
    held.set_sans_serif_family(crate::text_render::UI_SANS_FAMILY);
    held.set_serif_family(crate::text_render::UI_SERIF_FAMILY);
    held.set_monospace_family(crate::text_render::UI_MONOSPACE_FAMILY);
    Some(system_over(locale, held))
}

/// Where a native process looks for the product catalog, in order: a `fonts/` directory next to the
/// executable (an installed app bundle), the catalog mounted from the selected signed SDK in a Tilo app
/// sandbox, the catalog the Tilo image installs (absent on other systems), the immutable catalog named
/// by this build's manifest digest, then this build's verified artifact catalog, so a binary run from a
/// checkout sets text in the faces the product ships.
pub(crate) fn catalog_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = tilo_process::environment::environment()
        .paths
        .font_catalog
        .clone()
        .into_iter()
        .collect();
    roots.extend(
        std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(|dir| dir.join("fonts"))),
    );
    // Launcher owns this fixed read-only mount in the app's private namespace.
    // Each retained SDK can carry its catalog without replacing OS fonts.
    roots.push(PathBuf::from("/run/tilo-fonts"));
    roots.push(PathBuf::from("/usr/share/fonts/tilo"));
    roots.push(
        PathBuf::from("/usr/share/tilo/font-catalogs").join(tilo_font_catalog::manifest_sha256()),
    );
    let paths = &tilo_process::environment::environment().paths;
    for cache in paths.font_artifact_cache.iter().cloned().chain(
        paths
            .cache_dir()
            .map(|cache| cache.join("tilo/test-env/font-artifacts")),
    ) {
        roots.extend(tilo_font_catalog::prepared_catalogs(&cache));
    }
    roots.push(checkout_root());
    roots
}

/// The root a capture would set text from, without reading a font: the roots [`bundled_font_system`]
/// tries, checked for a manifest this build pins.
#[cfg(feature = "native")]
pub fn catalog_root() -> Option<PathBuf> {
    tilo_font_catalog::find_root(catalog_roots())
}

/// `TILO_FONT_CATALOG`: the variable that names the catalog a build reads instead of the one its
/// compiled-in path names.
pub use tilo_font_catalog::OVERRIDE_ENV;

/// Why no root has this build's catalog, naming the places that were tried: the message a capture
/// fails with, so the answer is one line away rather than a review of frames set in the wrong typeface.
#[cfg(feature = "native")]
pub(crate) fn catalog_missing_message() -> String {
    let roots: Vec<String> = catalog_roots()
        .iter()
        .map(|root| root.display().to_string())
        .collect();
    format!(
        "no font catalog for this build. Tried: {}. Run `tilolang check` (or `run`, `dev`, \
         `build`) once with network access: it fetches Tilo's fonts into the font artifact \
         cache, where this build looks, and `tilolang build` puts them in `fonts/` beside the \
         program. Or point {} at a catalog: a built app's `fonts/`, or {} on Tilo.",
        roots.join(", "),
        tilo_font_catalog::OVERRIDE_ENV,
        tilo_font_catalog::INSTALLED_ROOT,
    )
}

/// Load the product catalog from the first of `roots` that has one this build accepts, with `discover`
/// adding the host's fonts behind it.
pub(crate) fn load_first_catalog(
    roots: &[PathBuf],
    locale: &str,
    discover: impl Fn(&mut fontdb::Database),
) -> Result<FontSystem, Vec<FontCatalogError>> {
    let mut errors = Vec::new();
    for root in roots.iter().filter(|root| root.is_dir()) {
        match FontCatalog::product(root, locale).load_with_system(&discover) {
            Ok(font_system) => return Ok(font_system),
            Err(error) => errors.push(error),
        }
    }
    if errors.is_empty() {
        errors.push(FontCatalogError::at(
            roots.first().cloned().unwrap_or_default(),
            "no font catalog directory",
        ));
    }
    Err(errors)
}

/// `db` with every face's file mapped now, one mapping per file, in the
/// same face order and generic families.
///
/// fontdb opens a face's file by path whenever the face is read: each time
/// for a `File` source, and the first time for a lazily mapped one. Text is
/// shaped on the thread that lays it out, which in the compositor is the main
/// loop, and a path lookup there waits on the disk with the shell frozen.
/// Mapping is an open, a stat and an `mmap` per file and reads no font
/// bytes; a page of a face is read when shaping first touches it. A file
/// that cannot be mapped loses its faces, as it would have failed to load
/// when shaped.
pub(crate) fn mapped(db: &fontdb::Database) -> fontdb::Database {
    type Bytes = Arc<dyn AsRef<[u8]> + Send + Sync>;
    let mut files: HashMap<PathBuf, Option<Bytes>> = HashMap::new();
    let mut out = fontdb::Database::new();
    for face in db.faces() {
        let source = match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => {
                let bytes = files.entry(path.clone()).or_insert_with(|| {
                    tilo_files::native::mapped::MappedFile::open(path)
                        .map(|map| {
                            Arc::new(Mapped {
                                map,
                                path: path.clone(),
                            }) as Bytes
                        })
                        .inspect_err(|error| {
                            tracing::debug!(%error, path = %path.display(), "font file not mapped");
                        })
                        .ok()
                });
                let Some(bytes) = bytes else {
                    continue;
                };
                fontdb::Source::SharedFile(path.clone(), Arc::clone(bytes))
            }
            fontdb::Source::Binary(bytes) => fontdb::Source::Binary(Arc::clone(bytes)),
        };
        let mut info = face.clone();
        info.source = source;
        out.push_face_info(info);
    }
    out.set_sans_serif_family(db.family_name(&fontdb::Family::SansSerif));
    out.set_serif_family(db.family_name(&fontdb::Family::Serif));
    out.set_monospace_family(db.family_name(&fontdb::Family::Monospace));
    out.set_cursive_family(db.family_name(&fontdb::Family::Cursive));
    out.set_fantasy_family(db.family_name(&fontdb::Family::Fantasy));
    out
}

/// A mapped font file that notes the first time its bytes are asked for on a thread, which is
/// when text shaped there first reads it ([`font_files_read`]).
struct Mapped {
    map: tilo_files::native::mapped::MappedFile,
    path: PathBuf,
}

thread_local! {
    /// What text shaped on this thread has read ([`font_files_read`]).
    static FILES_READ: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

impl AsRef<[u8]> for Mapped {
    fn as_ref(&self) -> &[u8] {
        FILES_READ.with(|read| {
            let mut read = read.borrow_mut();
            if !read.contains(&self.path) {
                read.push(self.path.clone());
            }
        });
        self.map.as_ref()
    }
}

/// The font files whose bytes text on this thread has read so far, in the order it first read
/// them: a file that is mapped and never shaped from is never read. Shaping reads a file on the
/// thread that lays its text out, so a window's frames keep their own list.
#[must_use]
pub fn font_files_read() -> Vec<PathBuf> {
    FILES_READ.with(|read| read.borrow().clone())
}

/// How many font files text on this thread has read so far ([`font_files_read`]).
#[cfg(feature = "native")]
pub fn font_files_read_count() -> usize {
    FILES_READ.with(|read| read.borrow().len())
}

/// The names of the font files text on this thread read after the first `count` of them.
#[cfg(feature = "native")]
pub fn font_files_read_after(count: usize) -> Vec<String> {
    FILES_READ.with(|read| {
        read.borrow()
            .iter()
            .skip(count)
            .filter_map(|path| Some(path.file_name()?.to_string_lossy().into_owned()))
            .collect()
    })
}

/// The catalog roots this process's font systems were loaded from, canonical.
fn loaded_roots() -> &'static Mutex<HashSet<PathBuf>> {
    static ROOTS: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    ROOTS.get_or_init(Mutex::default)
}

/// The pinned SHA-256 of the catalog file at `path`, when `path` is a file of a catalog this
/// process set text from: what names the file to another process, which finds the catalog at
/// a path of its own.
#[cfg(all(feature = "native", target_os = "linux"))]
pub fn catalog_digest(path: &Path) -> Option<&'static str> {
    let manifest = tilo_font_catalog::manifest().ok()?;
    let roots = loaded_roots().lock_recover();
    let relative = roots.iter().find_map(|root| path.strip_prefix(root).ok())?;
    manifest
        .font
        .iter()
        .find(|asset| Path::new(&asset.file) == relative)
        .map(|asset| asset.sha256.as_str())
}

/// Keep one face per family, style, weight and stretch.
pub(crate) fn drop_duplicate_faces(db: &mut fontdb::Database) {
    let mut kept: HashMap<_, (fontdb::ID, PathBuf, u32)> = HashMap::new();
    let mut remove = Vec::new();
    for face in db.faces() {
        let path = match &face.source {
            fontdb::Source::File(path) | fontdb::Source::SharedFile(path, _) => path.clone(),
            fontdb::Source::Binary(_) => continue,
        };
        let key = (
            face.families
                .iter()
                .map(|(name, _)| name.to_lowercase())
                .collect::<Vec<_>>(),
            face.style,
            face.weight,
            face.stretch,
        );
        match kept.get_mut(&key) {
            Some(existing) if (&path, face.index) < (&existing.1, existing.2) => {
                remove.push(existing.0);
                *existing = (face.id, path, face.index);
            }
            Some(_) => remove.push(face.id),
            None => {
                kept.insert(key, (face.id, path, face.index));
            }
        }
    }
    for id in remove {
        db.remove_face(id);
    }
}

/// A font system over an already verified database, with Tilo's fallback.
pub(crate) fn system_over(locale: String, db: fontdb::Database) -> FontSystem {
    FontSystem::new_with_locale_and_db_and_fallback(locale, db, fallback::TiloFallback)
}

#[derive(Clone, Debug)]
pub struct FontCatalog {
    root: PathBuf,
    locale: String,
    fixtures: bool,
    system: bool,
}

#[derive(Debug, thiserror::Error)]
#[error("Tilo font packaging error at {path}: {problem}")]
pub struct FontCatalogError {
    path: PathBuf,
    problem: String,
}

impl FontCatalogError {
    #[allow(
        clippy::needless_pass_by_value,
        reason = "The error constructor accepts owned diagnostics and string literals and stores their formatted message."
    )]
    fn at(path: impl Into<PathBuf>, problem: impl ToString) -> Self {
        Self {
            path: path.into(),
            problem: problem.to_string(),
        }
    }
}

impl From<tilo_font_catalog::Error> for FontCatalogError {
    fn from(error: tilo_font_catalog::Error) -> Self {
        Self {
            path: error.path,
            problem: error.problem,
        }
    }
}

pub fn catalog_manifest_sha256() -> String {
    tilo_font_catalog::manifest_sha256()
}

/// The families of the fonts Tilo ships, in catalog order: the faces that look the same on every
/// machine, which a document that syncs can name.
pub fn shipped_families() -> Vec<String> {
    let mut families: Vec<String> = Vec::new();
    let assets = tilo_font_catalog::manifest().map_or(&[][..], |manifest| manifest.font.as_slice());
    for asset in assets.iter().filter(|asset| asset.scope == Scope::Product) {
        for face in &asset.faces {
            if !families.contains(&face.family) {
                families.push(face.family.clone());
            }
        }
    }
    families
}

/// Every family this device can set text in: the ones Tilo ships and the ones the machine has
/// installed, each once, sorted. What a person picks a reading face from.
#[must_use]
pub fn installed_families() -> Vec<String> {
    static FAMILIES: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    FAMILIES
        .get_or_init(|| {
            let mut families = shipped_families();
            families.extend(crate::text_render::TextRenderer::new().system_families());
            families.sort_unstable_by_key(|family| family.to_ascii_lowercase());
            families.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
            families
        })
        .clone()
}

/// The catalog every test lays its text out in: this build's pinned faces, none of the machine's.
#[cfg(any(test, feature = "test-support"))]
pub fn fixture_catalog() -> FontCatalog {
    fixture_catalog_in("en-US")
}

/// [`fixture_catalog`] for a test that shows text in another language.
#[cfg(any(test, feature = "test-support"))]
pub fn fixture_catalog_in(locale: impl Into<String>) -> FontCatalog {
    FontCatalog::controlled_fixture(fixture_root(), locale)
}

fn fixture_root() -> PathBuf {
    #[cfg(feature = "native")]
    if let Some(root) = catalog_root() {
        return root;
    }
    checkout_root()
}

#[allow(
    clippy::expect_used,
    reason = "test support only: the prepared fixture fonts always load, and a test cannot run without them"
)]
pub fn fixture_font_system() -> FontSystem {
    FontCatalog::controlled_fixture(fixture_root(), "en-US")
        .load()
        .expect("prepared canonical font fixture")
}

/// The product catalog at `root` with no host fonts behind it: what a test loads to see exactly what
/// one catalog directory sets text in.
#[cfg(test)]
pub(crate) fn catalog_font_system(root: &Path) -> Result<FontSystem, FontCatalogError> {
    FontCatalog::product(root, "en-US").load_with_system(|_| {})
}

#[cfg(any(test, feature = "test-support"))]
#[allow(
    clippy::expect_used,
    reason = "test support only: the prepared fixture fonts always load, and a test cannot run without them"
)]
pub fn fixture_renderer() -> crate::text_render::TextRenderer {
    crate::text_render::TextRenderer::with_font_catalog(&fixture_catalog())
        .expect("prepared canonical renderer fixture")
}

impl FontCatalog {
    pub fn product(root: impl Into<PathBuf>, locale: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            locale: locale.into(),
            fixtures: false,
            system: true,
        }
    }

    pub fn controlled_fixture(root: impl Into<PathBuf>, locale: impl Into<String>) -> Self {
        Self {
            root: root.into(),
            locale: locale.into(),
            fixtures: true,
            system: false,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn locale(&self) -> &str {
        &self.locale
    }

    pub fn load(&self) -> Result<FontSystem, FontCatalogError> {
        self.load_with_system(fontdb::Database::load_system_fonts)
    }

    fn load_with_system(
        &self,
        discover: impl FnOnce(&mut fontdb::Database),
    ) -> Result<FontSystem, FontCatalogError> {
        let root = self
            .root
            .canonicalize()
            .map_err(|e| FontCatalogError::at(&self.root, e))?;
        let bundle = tilo_startup_metrics::span("font-catalog-verify", || {
            verified_bundle(&root, self.fixtures)
        })?;
        loaded_roots().lock_recover().insert(root.clone());
        let mut db = bundle.db.clone();
        if self.system {
            tilo_startup_metrics::span("font-system-discover", || discover(&mut db));
            // Host copies of catalog families go before duplicates are
            // weighed: deduplication keeps the lowest path, and a system copy
            // under /usr would otherwise displace the catalog face.
            let remove: Vec<_> = db
                .faces()
                .filter(|face| {
                    !bundle.canonical.contains(&face.id)
                        && face
                            .families
                            .iter()
                            .any(|name| bundle.reserved.contains(&name.0.to_lowercase()))
                })
                .map(|face| face.id)
                .collect();
            for id in remove {
                db.remove_face(id);
            }
            drop_duplicate_faces(&mut db);
        }
        db.set_sans_serif_family(crate::text_render::UI_SANS_FAMILY);
        db.set_serif_family(crate::text_render::UI_SERIF_FAMILY);
        db.set_monospace_family(crate::text_render::UI_MONOSPACE_FAMILY);
        for (family, style) in &bundle.required {
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                style: *style,
                ..fontdb::Query::default()
            };
            if !db
                .query(&query)
                .is_some_and(|id| bundle.canonical.contains(&id))
            {
                return Err(FontCatalogError::at(
                    &root,
                    format!("required canonical family is unavailable: {family}"),
                ));
            }
        }
        Ok(FontSystem::new_with_locale_and_db_and_fallback(
            self.locale.clone(),
            db,
            fallback::TiloFallback,
        ))
    }

    /// Load canonical assets from host-provided bytes, with no filesystem or ambient fonts.
    pub fn load_bytes(
        &self,
        mut bytes: impl FnMut(&str) -> Option<Vec<u8>>,
    ) -> Result<FontSystem, FontCatalogError> {
        self.build_from_bytes(
            Path::new("canonical-fonts"),
            |_| true,
            |asset| {
                let data = bytes(&asset.file)
                    .ok_or_else(|| FontCatalogError::at(&asset.file, "missing font bytes"))?;
                verify_asset_bytes(asset, &data)?;
                Ok(fontdb::Source::Binary(Arc::new(data)))
            },
        )
    }

    /// Load the canonical core families required before a browser can mount.
    /// Script, symbol, math, and emoji assets remain absent until shaping
    /// reports demand and the host supplies their verified bytes.
    ///
    /// `bytes` gives each asset's bytes with the lowercase hex SHA-256 the
    /// page computed for them, checked as in [`Self::install_browser_asset`]:
    /// hashing them again here held back the first frame.
    /// # Errors
    /// Rejects a missing startup asset, or one whose digest is not the pinned
    /// one.
    pub fn load_browser_startup_bytes(
        &self,
        mut bytes: impl FnMut(&str) -> Option<(Vec<u8>, String)>,
    ) -> Result<FontSystem, FontCatalogError> {
        self.build_from_bytes(
            Path::new("canonical-browser-fonts"),
            |asset| asset.scope == Scope::Product && asset.browser_startup,
            |asset| {
                let (data, sha256) = bytes(&asset.file)
                    .ok_or_else(|| FontCatalogError::at(&asset.file, "missing font bytes"))?;
                asset.check_digest(Path::new(&asset.file), &sha256)?;
                Ok(fontdb::Source::Binary(Arc::new(data)))
            },
        )
    }

    /// Validate and add one canonical optional browser asset to a live font
    /// system. Returns `false` when the exact asset faces are already present.
    ///
    /// `sha256` is the lowercase hex SHA-256 of `data` as the page computed it
    /// with the browser's native, asynchronous digest; it is checked against
    /// the digest compiled into this build. Hashing the bytes again here held
    /// the page's main thread for about 350 ms a font. Bytes of another size
    /// cannot carry the pinned digest, and the page's loader has refused
    /// them already, so the size is not compared again here.
    /// # Errors
    /// Rejects unknown names, a digest other than the pinned one, or
    /// mismatched face metadata.
    pub fn install_browser_asset(
        &self,
        system: &mut FontSystem,
        name: &str,
        data: Vec<u8>,
        sha256: &str,
    ) -> Result<bool, FontCatalogError> {
        let manifest = parse_manifest(Path::new("canonical-browser-fonts/manifest.toml"))?;
        let asset = manifest
            .font
            .iter()
            .find(|asset| asset.scope == Scope::Product && asset.file == name)
            .ok_or_else(|| FontCatalogError::at(name, "unknown canonical font asset"))?;
        asset.check_digest(Path::new(&asset.file), sha256)?;
        if asset.faces.iter().all(|expected| {
            system.db().faces().any(|face| {
                face.index == expected.index
                    && face.post_script_name == expected.post_script_name
                    && face
                        .families
                        .iter()
                        .any(|family| tilo_families(expected).contains(&family.0.as_str()))
            })
        }) {
            return Ok(false);
        }
        let source = fontdb::Source::Binary(Arc::new(data));
        // Validate in an isolated database first. Even an internally
        // inconsistent release manifest must not partially mutate the live
        // renderer before returning its packaging error.
        let mut probe = fontdb::Database::new();
        let probe_ids = probe.load_font_source(source.clone());
        validate_faces(&probe, asset, &probe_ids, Path::new(name))?;
        let db = system.db_mut();
        let ids = db.load_font_source(source);
        validate_faces(db, asset, &ids, Path::new(name))?;
        set_tilo_families(db, asset, ids);
        Ok(true)
    }

    fn build_from_bytes(
        &self,
        root: &Path,
        include: impl Fn(&Asset) -> bool,
        mut source: impl FnMut(&Asset) -> Result<fontdb::Source, FontCatalogError>,
    ) -> Result<FontSystem, FontCatalogError> {
        let manifest_path = root.join("manifest.toml");
        let manifest = parse_manifest(&manifest_path)?;
        let mut db = fontdb::Database::new();
        let mut canonical = HashSet::new();
        let mut required = Vec::new();
        for asset in &manifest.font {
            if !(asset.scope.standalone() || self.fixtures && asset.scope.fixtures())
                || !include(asset)
            {
                continue;
            }
            let path = root.join(&asset.file);
            let ids = db.load_font_source(source(asset)?);
            validate_faces(&db, asset, &ids, &path)?;
            canonical.extend(set_tilo_families(&mut db, asset, ids));
            required.extend(required_families(asset));
        }
        db.set_sans_serif_family(crate::text_render::UI_SANS_FAMILY);
        db.set_serif_family(crate::text_render::UI_SERIF_FAMILY);
        db.set_monospace_family(crate::text_render::UI_MONOSPACE_FAMILY);
        for (family, style) in &required {
            let query = fontdb::Query {
                families: &[fontdb::Family::Name(family)],
                style: *style,
                ..fontdb::Query::default()
            };
            if !db.query(&query).is_some_and(|id| canonical.contains(&id)) {
                return Err(FontCatalogError::at(
                    root,
                    format!("required canonical family is unavailable: {family}"),
                ));
            }
        }
        Ok(FontSystem::new_with_locale_and_db_and_fallback(
            self.locale.clone(),
            db,
            fallback::TiloFallback,
        ))
    }
}

fn tilo_families(face: &Face) -> Vec<&str> {
    if face.tilo_families.is_empty() {
        vec![face.family.as_str()]
    } else {
        face.tilo_families.iter().map(String::as_str).collect()
    }
}

/// The files a browser host delivers before first paint.
pub(crate) fn browser_startup_files() -> Vec<&'static str> {
    tilo_font_catalog::manifest().map_or_else(
        |_| Vec::new(),
        |manifest| {
            manifest
                .font
                .iter()
                .filter(|asset| asset.scope == Scope::Product && asset.browser_startup)
                .map(|asset| asset.file.as_str())
                .collect()
        },
    )
}

/// The product files that set `families` upright or `italic`, in bold only when `bold`: what a host
/// that loads faces on demand fetches for text named in one of them.
pub(crate) fn product_files_for(families: &[&str], italic: bool, bold: bool) -> Vec<&'static str> {
    let Ok(manifest) = tilo_font_catalog::manifest() else {
        return Vec::new();
    };
    let style = if italic {
        fontdb::Style::Italic
    } else {
        fontdb::Style::Normal
    };
    manifest
        .font
        .iter()
        .filter(|asset| asset.scope == Scope::Product)
        .filter(|asset| {
            asset.faces.iter().any(|face| {
                face_style(face) == style
                    && face.post_script_name.contains("Bold") == bold
                    && tilo_families(face).iter().any(|family| {
                        families
                            .iter()
                            .any(|wanted| wanted.eq_ignore_ascii_case(family))
                    })
            })
        })
        .map(|asset| asset.file.as_str())
        .collect()
}

/// Every family and style `asset` must make available.
fn required_families(asset: &Asset) -> Vec<(String, fontdb::Style)> {
    asset
        .faces
        .iter()
        .flat_map(|face| {
            tilo_families(face)
                .into_iter()
                .map(move |family| (family.to_owned(), face_style(face)))
        })
        .collect()
}

/// Put each face of `asset`, already loaded and validated as `ids`, under
/// the families the manifest gives it. A face whose own name cannot tell it
/// apart from its siblings (the cuts of one optical family) gets the names
/// the toolkit asks for; the rest keep theirs. Returns the faces' ids, which
/// change for a renamed face.
fn set_tilo_families(
    db: &mut fontdb::Database,
    asset: &Asset,
    ids: impl IntoIterator<Item = fontdb::ID>,
) -> Vec<fontdb::ID> {
    ids.into_iter()
        .map(|id| {
            let Some(mut info) = db.face(id).cloned() else {
                return id;
            };
            let Some(expected) = asset
                .faces
                .iter()
                .find(|face| face.index == info.index && !face.tilo_families.is_empty())
            else {
                return id;
            };
            info.families = expected
                .tilo_families
                .iter()
                .map(|family| (family.clone(), fontdb::Language::English_UnitedStates))
                .collect();
            db.remove_face(id);
            db.push_face_info(info)
        })
        .collect()
}

fn face_style(face: &Face) -> fontdb::Style {
    if face.style == "italic" {
        fontdb::Style::Italic
    } else {
        fontdb::Style::Normal
    }
}

fn parse_manifest(path: &Path) -> Result<&'static Manifest, FontCatalogError> {
    tilo_font_catalog::manifest().map_err(|error| FontCatalogError::at(path, error.problem))
}

/// The lowercase hex SHA-256 a browser page reports for `bytes`, for tests
/// that install browser fonts the way the page does.
#[cfg(any(test, feature = "test-support"))]
#[must_use]
pub fn test_sha256(bytes: &[u8]) -> String {
    use sha2::Digest as _;
    hex::encode(sha2::Sha256::digest(bytes))
}

/// Reads browser font files under `root` with the digest a page would report, for
/// [`FontCatalog::load_browser_startup_bytes`] in tests.
#[cfg(any(test, feature = "test-support"))]
pub fn test_font_files(root: &Path) -> impl FnMut(&str) -> Option<(Vec<u8>, String)> + '_ {
    |name| {
        let bytes = std::fs::read(root.join(name)).ok()?;
        let digest = test_sha256(&bytes);
        Some((bytes, digest))
    }
}

fn verify_asset_bytes(asset: &Asset, data: &[u8]) -> Result<(), FontCatalogError> {
    Ok(asset.verify_bytes(Path::new(&asset.file), data)?)
}

fn validate_faces(
    db: &fontdb::Database,
    asset: &Asset,
    ids: &[fontdb::ID],
    path: &Path,
) -> Result<(), FontCatalogError> {
    if ids.len() != asset.faces.len() {
        return Err(FontCatalogError::at(
            path,
            format!("expected {} faces, loaded {}", asset.faces.len(), ids.len()),
        ));
    }
    for expected in &asset.faces {
        let found = ids
            .iter()
            .filter_map(|id| db.face(*id))
            .find(|face| face.index == expected.index);
        let valid = found.is_some_and(|face| {
            face.families.iter().any(|name| name.0 == expected.family)
                && face.post_script_name == expected.post_script_name
                && face.style == face_style(expected)
        });
        if !valid {
            return Err(FontCatalogError::at(
                path,
                format!(
                    "face {} must be {} / {} ({})",
                    expected.index, expected.family, expected.post_script_name, expected.style
                ),
            ));
        }
    }
    Ok(())
}

struct VerifiedBundle {
    db: fontdb::Database,
    canonical: HashSet<fontdb::ID>,
    reserved: HashSet<String>,
    required: Vec<(String, fontdb::Style)>,
}

type VerifiedBundles = HashMap<(PathBuf, bool), Arc<VerifiedBundle>>;

/// List a catalog root's faces once per process and hand every later load a
/// clone of the resulting database; cloning copies only face metadata, the
/// faces stay file-backed. A root that fails is not remembered, so a
/// repaired installation loads on the next attempt.
fn verified_bundle(root: &Path, fixtures: bool) -> Result<Arc<VerifiedBundle>, FontCatalogError> {
    static VERIFIED: OnceLock<Mutex<VerifiedBundles>> = OnceLock::new();
    let mut verified = VERIFIED.get_or_init(Mutex::default).lock_recover();
    let key = (root.to_path_buf(), fixtures);
    if let Some(bundle) = verified.get(&key) {
        return Ok(Arc::clone(bundle));
    }
    let bundle = Arc::new(verify_bundle(root, fixtures)?);
    verified.insert(key, Arc::clone(&bundle));
    Ok(bundle)
}

/// The catalog at `root` as the manifest compiled into this build lists it:
/// its manifest must be this build's byte for byte, and a catalog from outside
/// the image must have every file's pinned size. No font is opened: the
/// manifest states each face's names, style and weight
/// (`listed_faces_are_what_the_files_hold` holds it to what the files say), and
/// a face's bytes are read when text first needs it. The pinned hashes were
/// checked where the catalog was prepared; hashing it again read all 55 MB of
/// it before the first frame on a cold disk.
///
/// A catalog the image or a signed SDK installs ([`tilo_font_catalog::image_signed`]) is
/// covered by the signature that admitted those bytes, so its files are listed
/// without being opened or measured: only the files the compiled-in manifest
/// names are ever read, and `/usr` was verified when it was mounted.
fn verify_bundle(root: &Path, fixtures: bool) -> Result<VerifiedBundle, FontCatalogError> {
    verify_bundle_trusting(root, fixtures, tilo_font_catalog::image_signed(root))
}

/// [`verify_bundle`] with the image's trust made explicit: a root at `signed` has its files
/// listed from the manifest alone; any other has each checked against its pinned size.
fn verify_bundle_trusting(
    root: &Path,
    fixtures: bool,
    signed: bool,
) -> Result<VerifiedBundle, FontCatalogError> {
    tilo_font_catalog::check_manifest(root)?;
    let manifest = tilo_font_catalog::manifest()?;
    let mut db = fontdb::Database::new();
    let mut canonical = HashSet::new();
    let mut reserved = HashSet::new();
    let mut required = Vec::new();
    for asset in &manifest.font {
        if asset.scope == Scope::Fixture && !fixtures || !asset.scope.fixtures() {
            continue;
        }
        if asset.scope == Scope::Os && !fixtures && !asset.path_in(root)?.exists() {
            continue;
        }
        reserved.extend(asset.reserved_aliases.iter().map(|s| s.to_lowercase()));
        let path = if signed {
            // The signature covers the bytes; the manifest names which are ours.
            asset.path_in(root)?
        } else {
            asset.sized_in(root)?
        };
        for face in &asset.faces {
            canonical.insert(db.push_face_info(listed(face, fontdb::Source::File(path.clone()))));
        }
        required.extend(required_families(asset));
    }
    Ok(VerifiedBundle {
        db,
        canonical,
        reserved,
        required,
    })
}

/// `face` as the manifest lists it, set under Tilo's families.
fn listed(face: &Face, source: fontdb::Source) -> fontdb::FaceInfo {
    fontdb::FaceInfo {
        id: fontdb::ID::dummy(),
        source,
        index: face.index,
        families: tilo_families(face)
            .into_iter()
            .map(|family| (family.to_owned(), fontdb::Language::English_UnitedStates))
            .collect(),
        post_script_name: face.post_script_name.clone(),
        style: face_style(face),
        weight: fontdb::Weight(face.weight),
        stretch: fontdb::Stretch::Normal,
        monospaced: false,
    }
}

pub fn configured_font_system_with_catalog(
    catalog: &FontCatalog,
) -> Result<FontSystem, FontCatalogError> {
    catalog.load()
}
