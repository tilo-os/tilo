//! Which app surface the changes an app makes are decided against.
//!
//! Every signed op names the content hash of its app's compiled surface
//! (`surface.json`, [`crate::surface::SurfaceFile`]): the build tool compiles
//! it from the `surface.toml` an author writes, and that compiled form is what
//! an author's package ships at its payload root and a built-in app carries.
//! Whoever starts the app names that file ([`SURFACE_FILE_ENV`]) and its hash
//! ([`SURFACE_HASH_ENV`]): the launcher the file in the package it runs,
//! `tilolang run`/`dev` the app's committed file. The app reads it, checks the
//! hash and registers it ([`register_named`]); an app's own binary does not
//! carry the file. A host that runs an app in its own process (the shell's
//! built-in apps, the web build) carries its compiled file's text instead
//! ([`register_built_in`]). Either way the surface is kept as one form
//! ([`crate::surface::canonical`]), whose hash the changes name; the bytes
//! are kept in the app's content store, from where they reach the devices
//! and relays that decide its changes.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock};
use tilo_actions::surface::Surface;
use tilo_lock::MutexRecover as _;

/// The variable naming the path of the app's `surface.toml`.
pub const SURFACE_FILE_ENV: &str = "TILO_SURFACE";
/// The variable carrying the lowercase hex hash of that file, as whoever
/// started the app read it.
pub const SURFACE_HASH_ENV: &str = "TILO_SURFACE_HASH";

/// A surface this process was named: the bytes a change names by hash, and
/// those bytes parsed, `None` when they do not parse (and so decide nothing).
struct Named {
    hash: [u8; 32],
    bytes: &'static [u8],
    file: Option<Arc<crate::surface::SurfaceFile>>,
    /// The surface is the host's own ([`Surfaces::register_built_in`]), not a package's: the
    /// workspaces it keeps declare its types whatever version they run, as it has none.
    built_in: bool,
}

impl Named {
    fn new(
        app_id: &str,
        hash: [u8; 32],
        bytes: &'static [u8],
        parsed: Result<crate::surface::SurfaceFile, String>,
        built_in: bool,
    ) -> Self {
        let file = match parsed {
            Ok(file) => Some(Arc::new(file)),
            Err(error) => {
                tracing::warn!(app = app_id, %error, "the app's surface does not parse; it declares no records, reads or footprints");
                None
            }
        };
        Self {
            hash,
            bytes,
            file,
            built_in,
        }
    }
}

/// The two surfaces compiled from one built-in app's declarations.
pub struct BuiltInPackage {
    pub app: &'static str,
    pub provider: &'static [u8],
    pub package: &'static [u8],
}

/// The app surfaces a device knows, by app: what the changes to its records are decided
/// against. A device knows its process's ([`Surfaces::process`]), which every free function of
/// this module reads and names into; a test that runs several devices in one process, or many
/// tests side by side, gives each device one of its own, so a surface one names is not a surface
/// another knows.
#[derive(Default)]
pub struct Surfaces {
    named: Mutex<BTreeMap<String, Named>>,
    packages: OnceLock<&'static [BuiltInPackage]>,
    /// The workspace records the system keeps for apps ([`crate::WORKSPACE_DOCUMENTS`]), by the
    /// app that keeps each: declared from their types as the device starts
    /// ([`Self::declare_system`]), whether or not the app is installed here.
    system: Mutex<BTreeMap<String, Vec<Arc<Surface>>>>,
    /// Counts the surfaces named so far ([`Self::registered`]).
    count: std::sync::atomic::AtomicU64,
}

impl Surfaces {
    /// The surfaces this process knows: those the apps it runs named.
    #[must_use]
    pub fn process() -> &'static Arc<Self> {
        static PROCESS: OnceLock<Arc<Surfaces>> = OnceLock::new();
        PROCESS.get_or_init(Arc::default)
    }

    /// How many times an app's surface was named here: a change decided against a surface that
    /// was not here may be decided again once this moves.
    #[must_use]
    pub fn registered(&self) -> u64 {
        self.count.load(std::sync::atomic::Ordering::Acquire)
    }

    /// A surface became readable other than by being named: an app's update installed it. A
    /// change decided against a surface that was not here may be decided again
    /// ([`Self::registered`] moves).
    pub fn arrived(&self) {
        self.count.fetch_add(1, std::sync::atomic::Ordering::AcqRel);
    }

    /// Name `json`, the compiled surface of an app a host runs in its own process (built into the
    /// host, no package of its own), for `app_id`, unless a package already named one.
    pub fn register_built_in(&self, app_id: &str, json: &'static str) {
        if crate::surface::canonical_json(json).as_deref() != Some(json) {
            tracing::warn!(
                app = app_id,
                "the app's built-in surface is not the canonical compiled form; it declares no resources, reads or footprints"
            );
            return;
        }
        let hash = *blake3::hash(json.as_bytes()).as_bytes();
        if let std::collections::btree_map::Entry::Vacant(entry) =
            self.named.lock_recover().entry(app_id.to_owned())
        {
            let parsed = crate::surface::SurfaceFile::from_json(json);
            entry.insert(Named::new(app_id, hash, json.as_bytes(), parsed, true));
            self.arrived();
        }
    }

    /// Name `bytes`, the compiled surface of an app built into this build (such as a built-in
    /// tilolang app running in the workspace service with no installed `.tapp` package), for
    /// `app_id`, unless a package already named one.
    pub fn register_built_in_bytes(&self, app_id: &str, bytes: &[u8]) {
        let mut file = match crate::surface::SurfaceFile::compiled(bytes) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(
                    app = app_id,
                    %error,
                    "the app's built-in surface is not the compiled form; it declares no resources, reads or footprints"
                );
                return;
            }
        };
        if let Some(verb) = file
            .resources
            .iter()
            .flat_map(|resource| &resource.verbs)
            .find(|verb| crate::Stamp::RESERVED_VERBS.contains(&verb.id.as_str()))
        {
            tracing::warn!(
                app = app_id,
                verb = verb.id,
                "the app's built-in surface names a reserved verb; it declares no resources, reads or footprints"
            );
            return;
        }
        file.resources
            .retain(|resource| !self.keeps_system(&resource.kind));
        let hash = *blake3::hash(bytes).as_bytes();
        let mut named = self.named.lock_recover();
        if let std::collections::btree_map::Entry::Vacant(entry) = named.entry(app_id.to_owned()) {
            let bytes = held_bytes(hash, bytes);
            entry.insert(Named::new(app_id, hash, bytes, Ok(file), true));
            self.arrived();
        }
    }

    /// Name `bytes`, the compiled surface (`surface.json`) the signed package `app_id` ships, as
    /// the one it runs with, replacing any held before (an update of the app). Bytes that are not
    /// the canonical compiled form name none.
    ///
    /// A record the system keeps ([`Self::declare_system`]) is declared from its type on every
    /// device, so the package's copy of it neither declares nor judges it: the kinds the system
    /// declares here are left out of what the package declares, while the bytes and their hash —
    /// what its changes name — stay as the package ships them. A kind the system does not declare
    /// here stays the package's, so a package is still the one place its type is written.
    ///
    /// A package that declares one of the verbs the platform reserves
    /// ([`crate::Stamp::RESERVED_VERBS`]) names none: under one a change may write past any
    /// surface's write set, so no app may take one for an action of its own.
    pub fn register_package(&self, app_id: &str, bytes: &[u8]) {
        let mut file = match crate::surface::SurfaceFile::compiled(bytes) {
            Ok(file) => file,
            Err(error) => {
                tracing::warn!(
                    app = app_id,
                    %error,
                    "the app's surface is not the compiled form; it declares no resources, reads or footprints"
                );
                return;
            }
        };
        if let Some(verb) = file
            .resources
            .iter()
            .flat_map(|resource| &resource.verbs)
            .find(|verb| crate::Stamp::RESERVED_VERBS.contains(&verb.id.as_str()))
        {
            tracing::warn!(
                app = app_id,
                verb = verb.id,
                "the app declares a verb the platform reserves; its surface is refused"
            );
            return;
        }
        file.resources
            .retain(|resource| !self.keeps_system(&resource.kind));
        let hash = *blake3::hash(bytes).as_bytes();
        if self
            .named
            .lock_recover()
            .get(app_id)
            .is_some_and(|named| !named.built_in && named.hash == hash)
        {
            return;
        }
        // Kept for the process's life, once per distinct surface.
        let bytes = held_bytes(hash, bytes);
        self.named.lock_recover().insert(
            app_id.to_owned(),
            Named::new(app_id, hash, bytes, Ok(file), false),
        );
        self.arrived();
    }

    /// The packages this host compiled alongside its built-in record providers.
    pub fn name_packages(&self, packages: &'static [BuiltInPackage]) {
        self.packages.get_or_init(|| packages);
    }

    /// Only the built-in provider may serve its matching package. Installing an
    /// app replaces the provider, even if its bytes happen to be identical.
    #[must_use]
    pub fn serves_package(&self, app: &str, provider: &[u8], package: &[u8]) -> bool {
        self.packages.get().is_some_and(|packages| {
            packages
                .iter()
                .any(|pair| pair.app == app && pair.provider == provider && pair.package == package)
        }) && self
            .named
            .lock_recover()
            .get(app)
            .is_some_and(|named| named.built_in && named.bytes == provider)
    }

    /// Whether `app`'s surface is the host's own ([`Self::register_built_in`]), with no package
    /// and so no version to pin: every workspace declares its types.
    #[must_use]
    pub fn is_built_in(&self, app: &str) -> bool {
        self.named
            .lock_recover()
            .get(app)
            .is_some_and(|named| named.built_in)
    }

    /// The hash of the surface `app_id`'s changes are decided against.
    #[must_use]
    pub fn hash_of(&self, app_id: &str) -> Option<[u8; 32]> {
        self.named
            .lock_recover()
            .get(app_id)
            .map(|named| named.hash)
    }

    /// Every app's surface known here, parsed: a surface that does not parse carries none.
    #[must_use]
    pub fn every(&self) -> Vec<Arc<crate::surface::SurfaceFile>> {
        self.named
            .lock_recover()
            .values()
            .filter_map(|named| named.file.clone())
            .collect()
    }

    /// The surface bytes of `app_id` in the form it is kept by ([`crate::surface::canonical`]),
    /// when known here.
    #[must_use]
    pub fn bytes_of(&self, app_id: &str) -> Option<&'static [u8]> {
        self.named
            .lock_recover()
            .get(app_id)
            .map(|named| named.bytes)
    }

    /// Declare `resource`, the type of a workspace record the system keeps for `app`
    /// ([`crate::WORKSPACE_DOCUMENTS`]), on this device: every device keeps and judges that
    /// record's writes by it, whether or not the app is installed here.
    ///
    /// # Panics
    /// The table names no such record of `app`: a kind the system keeps is listed there first.
    pub fn declare_system(&self, app: &str, resource: Surface) {
        assert!(
            crate::WORKSPACE_DOCUMENTS
                .iter()
                .any(|kept| kept.app == app && kept.kind == resource.kind),
            "{app}'s {} is no workspace record the system keeps",
            resource.kind
        );
        let mut system = self.system.lock_recover();
        let kept = system.entry(app.to_owned()).or_default();
        kept.retain(|known| known.kind != resource.kind);
        kept.push(Arc::new(resource));
        drop(system);
        self.arrived();
    }

    /// The type the system declares for `kind` when it is a workspace record the system keeps for
    /// `app` ([`Self::declare_system`]): what judges that record's writes on every device, whatever
    /// version of `app` a change names. Another app's record of that kind is no such record.
    #[must_use]
    pub fn system_resource(&self, app: &str, kind: &str) -> Option<Arc<Surface>> {
        self.system
            .lock_recover()
            .get(app)?
            .iter()
            .find(|resource| resource.kind == kind)
            .cloned()
    }

    /// Whether the system declares `kind` as a workspace record it keeps for `app`
    /// ([`Self::system_resource`]), asked without taking the type.
    #[must_use]
    pub fn declares_system(&self, app: &str, kind: &str) -> bool {
        self.system
            .lock_recover()
            .get(app)
            .is_some_and(|kept| kept.iter().any(|resource| resource.kind == kind))
    }

    /// Whether `kind` is a workspace record the system keeps ([`Self::declare_system`]).
    #[must_use]
    pub fn keeps_system(&self, kind: &str) -> bool {
        self.system
            .lock_recover()
            .values()
            .flatten()
            .any(|resource| resource.kind == kind)
    }

    /// Every resource `app_id` keeps whose type this device knows: those its surface declares,
    /// and the records the system keeps for it ([`Self::declare_system`]). What the kinds of an
    /// app, the store's types and the reads of another app's records all read.
    #[must_use]
    pub fn resources_of(&self, app_id: &str) -> Vec<Surface> {
        let mut resources = self
            .surface_of(app_id)
            .map_or_else(Vec::new, |surface| surface.resources.clone());
        resources.extend(
            self.system
                .lock_recover()
                .get(app_id)
                .into_iter()
                .flatten()
                .map(|resource| Surface::clone(resource)),
        );
        resources
    }

    /// Every resource known here ([`Self::resources_of`]), by the app it is of.
    #[must_use]
    pub fn resources(&self) -> Vec<(String, Surface)> {
        let mut apps: std::collections::BTreeSet<String> = self
            .named
            .lock_recover()
            .iter()
            .filter(|(_, named)| named.file.is_some())
            .map(|(app, _)| app.clone())
            .collect();
        apps.extend(self.system.lock_recover().keys().cloned());
        apps.into_iter()
            .flat_map(|app| {
                self.resources_of(&app)
                    .into_iter()
                    .map(move |resource| (app.clone(), resource))
            })
            .collect()
    }

    /// Every resource kind `app_id` keeps whose type this device knows
    /// ([`Self::resources_of`]): the kinds of the records it keeps.
    #[must_use]
    pub fn kinds_of(&self, app_id: &str) -> Vec<String> {
        // Read off the surface as it is held: a write asks for the kinds of its app's records,
        // and copying every type it declares to read their names cost each write the whole
        // surface.
        let mut kinds: Vec<String> = self.surface_of(app_id).map_or_else(Vec::new, |surface| {
            surface
                .resources
                .iter()
                .map(|resource| resource.kind.clone())
                .collect()
        });
        kinds.extend(
            self.system
                .lock_recover()
                .get(app_id)
                .into_iter()
                .flatten()
                .map(|resource| resource.kind.clone()),
        );
        kinds
    }

    /// The resource kinds of other apps `app_id`'s surface imports (`reads`): the joins to their
    /// records it declares, and may write as its own where the workspace runs it.
    #[must_use]
    pub fn reads_of(&self, app_id: &str) -> Vec<String> {
        self.surface_of(app_id)
            .map_or_else(Vec::new, |surface| surface.reads.clone())
    }

    /// Every resource kind `app_id` writes as its own: those it declares
    /// ([`Self::kinds_of`]) and those it imports ([`Self::reads_of`]).
    #[must_use]
    pub fn writes_kinds_of(&self, app_id: &str) -> Vec<String> {
        let mut kinds = self.kinds_of(app_id);
        kinds.extend(self.reads_of(app_id));
        kinds.sort();
        kinds.dedup();
        kinds
    }

    /// Every resource kind known here ([`Self::resources`]), by the app it is of.
    #[must_use]
    pub fn kinds(&self) -> Vec<(String, String)> {
        self.resources()
            .into_iter()
            .map(|(app, resource)| (app, resource.kind))
            .collect()
    }

    /// `app_id`'s surface as parsed, once when it was named.
    fn surface_of(&self, app_id: &str) -> Option<Arc<crate::surface::SurfaceFile>> {
        self.named.lock_recover().get(app_id)?.file.clone()
    }

    /// Whether this app's declaration keeps the resource on its author's device. Admission
    /// checks the resolved kind, without copying the package's fields or verb schemas.
    #[must_use]
    pub fn kept_on_device(&self, app_id: &str, kind: &str) -> Option<bool> {
        let file = self.surface_of(app_id)?;
        let resource = file
            .resources
            .iter()
            .find(|resource| resource.kind == kind)?;
        Some(matches!(
            resource.readers,
            Some(tilo_actions::surface::ReaderRule::Author { here: true, .. })
        ))
    }

    /// The other apps known here whose surface reads a resource kind of `owner`'s
    /// ([`reads_app`]): the apps whose windows show what `owner` writes.
    #[must_use]
    pub fn readers_of(&self, owner: &str) -> Vec<String> {
        let kinds = self.kinds_of(owner);
        let kept = |read: &String| {
            kinds.contains(read)
                || crate::WORKSPACE_DOCUMENTS
                    .iter()
                    .any(|kept| kept.app == owner && kept.kind == read)
        };
        self.named
            .lock_recover()
            .iter()
            .filter(|(app, named)| {
                app.as_str() != owner
                    && named
                        .file
                        .as_ref()
                        .is_some_and(|file| file.reads.iter().any(kept))
            })
            .map(|(app, _)| app.clone())
            .collect()
    }
}

/// How many times an app's surface was named in this process: a change
/// decided against a surface that was not here may be decided again once
/// this moves.
#[must_use]
pub fn registered() -> u64 {
    Surfaces::process().registered()
}

/// A surface became readable other than by being named: an app's update
/// installed it. A change decided against a surface that was not here may
/// be decided again ([`registered`] moves).
pub fn arrived() {
    Surfaces::process().arrived();
}

/// Name `bytes`, the compiled surface whoever started the app named, for
/// `app_id`, when they hash to `hash`, the hash it was named with.
pub fn register_named(app_id: &str, bytes: &[u8], hash: &str) -> Result<(), String> {
    let expected =
        parse_hash(hash).ok_or_else(|| format!("{SURFACE_HASH_ENV} is not a hash: {hash:?}"))?;
    if *blake3::hash(bytes).as_bytes() != expected {
        return Err(format!(
            "the surface file {SURFACE_FILE_ENV} names does not hash to {SURFACE_HASH_ENV}"
        ));
    }
    register_package(app_id, bytes);
    Ok(())
}

/// Name `json`, the compiled surface an app a host runs in its own process
/// (built into the host, no package of its own) carries, for `app_id`,
/// unless a package already named one.
pub fn register_built_in(app_id: &str, json: &'static str) {
    Surfaces::process().register_built_in(app_id, json);
}

/// Name `bytes`, the compiled surface of a built-in app compiled into this build,
/// for `app_id`, unless a package already named one.
pub fn register_built_in_bytes(app_id: &str, bytes: &[u8]) {
    Surfaces::process().register_built_in_bytes(app_id, bytes);
}

/// Name `bytes`, the compiled surface (`surface.json`) the signed package
/// `app_id` ships, as the one it runs with, replacing any its host held
/// before (an update of the app). Bytes that are not the compiled form name
/// none.
pub fn register_package(app_id: &str, bytes: &[u8]) {
    Surfaces::process().register_package(app_id, bytes);
}

/// The bytes of surface `hash`, kept once however many apps or launches
/// name it.
fn held_bytes(hash: [u8; 32], bytes: &[u8]) -> &'static [u8] {
    static HELD: OnceLock<Mutex<BTreeMap<[u8; 32], &'static [u8]>>> = OnceLock::new();
    let mut held = HELD.get_or_init(Mutex::default).lock_recover();
    held.entry(hash)
        .or_insert_with(|| Box::leak(bytes.to_vec().into_boxed_slice()))
}

fn kinds() -> &'static Mutex<BTreeMap<String, String>> {
    static KINDS: OnceLock<Mutex<BTreeMap<String, String>>> = OnceLock::new();
    KINDS.get_or_init(Mutex::default)
}

/// Records of kind `kind` belong to the app `app_id`.
pub fn register_kind(kind: &str, app_id: &str) {
    kinds()
        .lock_recover()
        .insert(kind.to_owned(), app_id.to_owned());
}

/// The app that keeps records of kind `kind`, when this process knows it: a
/// link naming the kind reaches the app that declares it without naming that
/// app itself.
#[must_use]
pub fn app_of_kind(kind: &str) -> Option<String> {
    kinds().lock_recover().get(kind).cloned()
}

/// The name an app publishes the verb `id` under, when a surface this process knows declares
/// it: a tilolang app offers its actions by the names its code declares, while a change of one
/// claims the id the declaration keeps, and a caller's signed invocation names the offered one.
#[must_use]
pub fn published_name(id: &str) -> Option<String> {
    if id.is_empty() {
        return None;
    }
    every().into_iter().find_map(|file| {
        file.resources.iter().find_map(|resource| {
            resource
                .verbs
                .iter()
                .find(|verb| verb.id == id)
                .map(|verb| verb.offered().to_owned())
        })
    })
}

/// The hash of the surface the changes to a record of kind `kind` are
/// decided against: its app's.
#[must_use]
pub fn hash_of_kind(kind: &str) -> Option<[u8; 32]> {
    let app = kinds().lock_recover().get(kind)?.clone();
    hash_of(&app)
}

/// The hash of the surface `app_id`'s changes are decided against.
#[must_use]
pub fn hash_of(app_id: &str) -> Option<[u8; 32]> {
    Surfaces::process().hash_of(app_id)
}

/// Every app's surface this process carries, parsed: a surface that does not
/// parse carries none.
#[must_use]
pub fn every() -> Vec<Arc<crate::surface::SurfaceFile>> {
    Surfaces::process().every()
}

/// The surface bytes of `app_id` in the form it is kept by
/// ([`crate::surface::canonical`]), when this process carries them.
#[must_use]
pub fn bytes_of(app_id: &str) -> Option<&'static [u8]> {
    Surfaces::process().bytes_of(app_id)
}

/// `app_id`'s surface as parsed, once when it was named: every check of a
/// change reads it, and a surface is tens of kilobytes. `None` when this
/// process holds no surface for the app, or it does not parse (logged when it
/// was named).
fn surface_of(app_id: &str) -> Option<Arc<crate::surface::SurfaceFile>> {
    Surfaces::process().surface_of(app_id)
}

/// What the surface of the app that declares `kind` says of it, when this process knows that
/// surface.
#[must_use]
pub fn resource_surface(kind: &str) -> Option<Surface> {
    Surfaces::process()
        .resources()
        .into_iter()
        .map(|(_, resource)| resource)
        .find(|resource| resource.kind == kind)
}

/// The kind of `app_id`'s own record of a workspace, the first its surface declares: the resource
/// whose `open` shows an item of that record. `None` when this process holds no surface for it.
#[must_use]
pub fn primary_kind(app_id: &str) -> Option<String> {
    surface_of(app_id)?
        .own_resource()
        .map(|surface| surface.kind.clone())
}

/// Whether `action` of `app_id` shows something in a window of the app, on
/// whatever resource it is invoked, as its surface declares
/// ([`tilo_actions::surface::Surface::shows`]). False when this process holds
/// no surface for it.
#[must_use]
pub fn shows(app_id: &str, action: &str) -> bool {
    surface_of(app_id).is_some_and(|file| {
        file.resources
            .iter()
            .any(|surface| surface.shows.iter().any(|shown| shown == action))
    })
}

/// The person-record kinds `app_id`'s surface declares (its
/// `ResourceApp::PERSON_RESOURCES`, as `PersonKind::profile`): the records it
/// may keep in, or read from, the person's own workspace. Empty when this
/// process holds no surface for it.
#[must_use]
pub fn person_resource_types(app_id: &str) -> Vec<String> {
    surface_of(app_id)
        .map(|file| {
            file.resources
                .iter()
                .filter(|surface| surface.person)
                .map(|surface| surface.kind.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[must_use]
pub fn keeps_person_resource(app_id: &str, kind: &str) -> bool {
    (app_id == "so.tilo.lang.views" && kind == "tl.so.tilo.lang.views")
        || person_resource_types(app_id)
            .iter()
            .any(|known| known == kind)
}

/// Whether `reader`'s surface declares that it reads a resource kind of
/// `owner`'s (its `reads`): the read-only join to `owner`'s records an app
/// may hold. `owner`'s kinds are its surface's resources and the workspace
/// records it keeps ([`crate::WORKSPACE_DOCUMENTS`]). False when this process
/// holds no surface of `reader`.
#[must_use]
pub fn reads_app(reader: &str, owner: &str) -> bool {
    let Some(reader) = surface_of(reader) else {
        return false;
    };
    let kinds = Surfaces::process().kinds_of(owner);
    reader.reads.iter().any(|read| {
        kinds.contains(read)
            || crate::WORKSPACE_DOCUMENTS
                .iter()
                .any(|kept| kept.app == owner && kept.kind == read)
    })
}

/// The other apps whose surface reads a resource kind of `owner`'s ([`Surfaces::readers_of`]).
#[must_use]
pub fn readers_of(owner: &str) -> Vec<String> {
    Surfaces::process().readers_of(owner)
}

/// Parse a lowercase hex hash, as [`SURFACE_HASH_ENV`] carries it.
#[must_use]
pub fn parse_hash(hex: &str) -> Option<[u8; 32]> {
    let bytes = hex::decode(hex.trim()).ok()?;
    bytes.try_into().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The compiled form of the authored surface `toml`, as the build tools write it.
    fn compiled(toml: &str) -> String {
        tilo_surface_compile::compile(toml).expect("a surface")
    }

    tilo_test_env::scenario! {
        /// The surfaces this process holds, each case under an app id no other case names.
        fn a_registered_surface_is_held_under_its_app_and_decides_what_it_names;

        phase only_the_kinds_a_surface_marks_are_the_persons;
        {
            let file = compiled(
                "[[resources]]\nkind = \"test.shared\"\nlabel = \"Shared\"\nversion = 1\n\n[[resources]]\nkind = \"test.history\"\nlabel = \"History\"\nperson = true\nversion = 1\n",
            );
            register_package("test.person-kinds", file.as_bytes());
            assert_eq!(person_resource_types("test.person-kinds"), ["test.history"]);
            assert!(keeps_person_resource("test.person-kinds", "test.history"));
            assert!(!keeps_person_resource("test.person-kinds", "test.shared"));
            assert!(!keeps_person_resource("test.unknown-app", "test.history"));
        }

        phase a_launched_package_surface_replaces_the_one_held;
        {
            let first = compiled(
                "[[resources]]\nkind = \"test.pkg\"\nlabel = \"Pkg\"\nversion = 1\n",
            );
            register_package("test.package-surface", first.as_bytes());
            let package = compiled(
                "[[resources]]\nkind = \"test.pkg\"\nlabel = \"Pkg\"\nversion = 2\n\n[[resources]]\nkind = \"test.pkg-history\"\nlabel = \"History\"\nperson = true\nversion = 1\n",
            );
            register_package("test.package-surface", package.as_bytes());
            assert_eq!(
                hash_of("test.package-surface"),
                Some(*blake3::hash(package.as_bytes()).as_bytes())
            );
            assert_eq!(bytes_of("test.package-surface"), Some(package.as_bytes()));
            assert_eq!(
                person_resource_types("test.package-surface"),
                ["test.pkg-history"]
            );
        }

        phase a_named_surface_registers_only_when_it_hashes_to_its_name;
        {
            let file = compiled(
                "[[resources]]\nkind = \"test.named\"\nlabel = \"Named\"\nversion = 1\n",
            );
            let hash = blake3::hash(file.as_bytes()).to_hex().to_string();

            let other = hex::encode([1; 32]);
            assert!(register_named("test.surface-a", file.as_bytes(), &other).is_err());
            assert!(register_named("test.surface-a", file.as_bytes(), "not hex").is_err());
            assert_eq!(hash_of("test.surface-a"), None, "nothing named");

            register_named("test.surface-a", file.as_bytes(), &hash).unwrap();
            assert_eq!(
                hash_of("test.surface-a"),
                Some(*blake3::hash(file.as_bytes()).as_bytes())
            );
            assert_eq!(bytes_of("test.surface-a"), Some(file.as_bytes()));
            assert_eq!(parse_hash(&hex::encode([7; 32])), Some([7; 32]));
        }

        phase a_record_the_system_declares_is_the_systems_to_judge;
        {
            // A record the system keeps, declared here as the device declares it.
            let system = compiled(
                "[[resources]]\nkind = \"workspace.emoji\"\nlabel = \"Workspace emoji\"\nversion = 1\n",
            );
            let kept = crate::surface::SurfaceFile::compiled(system.as_bytes()).expect("a surface");
            Surfaces::process().declare_system("tilo.workspace", kept.resources[0].clone());

            // A package that publishes the record beside its own kinds keeps its bytes — the
            // hash its changes name — and its own kinds, while the system's declaration is the
            // one that judges the record.
            let package = compiled(
                "[[resources]]\nkind = \"test.keeps\"\nlabel = \"Mine\"\nversion = 1\n\n[[resources]]\nkind = \"workspace.emoji\"\nlabel = \"Emoji\"\nversion = 1\n",
            );
            register_package("test.keeps-system", package.as_bytes());
            assert_eq!(
                bytes_of("test.keeps-system"),
                Some(package.as_bytes()),
                "its bytes stay what its changes name"
            );
            assert_eq!(
                Surfaces::process().kinds_of("test.keeps-system"),
                ["test.keeps"],
                "its own kind stays; the record the system keeps is the system's"
            );
        }

        phase a_package_declaring_a_reserved_verb_names_no_surface;
        {
            for verb in crate::Stamp::RESERVED_VERBS {
                let app = format!("test.reserves-{}", verb.trim_start_matches('$'));
                let file = compiled(&format!(
                    "[[resources]]\nkind = \"test.reserves\"\nlabel = \"Reserves\"\nversion = 1\n\n[[resources.verbs]]\nid = \"{verb}\"\nkind = \"undoable\"\n"
                ));
                register_package(&app, file.as_bytes());
                assert_eq!(bytes_of(&app), None, "{verb}: its surface is refused");
            }
            assert!(crate::Stamp::RESERVED_VERBS.contains(&crate::Stamp::MIGRATE_VERB));
        }

        phase a_surface_in_the_authored_form_names_none;
        {
            let toml = b"[[resources]]\nkind = \"test.toml\"\nlabel = \"Toml\"\nversion = 1\n";
            let hash = blake3::hash(toml).to_hex().to_string();
            register_named("test.surface-toml", toml, &hash)
                .expect("it hashes to its name");
            assert_eq!(
                hash_of("test.surface-toml"),
                None,
                "the authored form is not a surface a change is decided against"
            );
            register_package("test.surface-toml", toml);
            assert_eq!(bytes_of("test.surface-toml"), None);
        }

        phase only_the_matching_built_in_provider_serves_its_packaged_contract;
        {
            const APP: &str = "test.built-in-package";
            const PROVIDER: &[u8] =
                br#"{"resources":[{"kind":"test.item","label":"Item","version":1}]}"#;
            const PACKAGE: &[u8] =
                br#"{"resources":[{"kind":"test.item","label":"Item","version":2}]}"#;
            let host = Surfaces::default();
            host.name_packages(&[BuiltInPackage { app: APP, provider: PROVIDER, package: PACKAGE }]);
            host.register_built_in_bytes(APP, PROVIDER);
            assert!(host.serves_package(APP, PROVIDER, PACKAGE));
            assert!(!host.serves_package(APP, PACKAGE, PACKAGE));
            assert!(!host.serves_package(APP, PROVIDER, PROVIDER));
            host.register_package(APP, PROVIDER);
            assert!(!host.serves_package(APP, PROVIDER, PACKAGE));
        }

        phase a_built_in_surface_never_replaces_a_packages;
        {
            static BUILT_JSON: &str =
                r#"{"resources":[{"kind":"test.built","label":"Built","version":1}]}"#;
            register_built_in("test.built-in", BUILT_JSON);
            assert_eq!(bytes_of("test.built-in"), Some(BUILT_JSON.as_bytes()));
            assert_eq!(
                primary_kind("test.built-in"),
                Some("test.built".to_owned()),
                "the compiled form is what decides, without the file here"
            );
            assert!(
                every()
                    .iter()
                    .any(|file| file.resources.first().is_some_and(|r| r.kind == "test.built")),
                "every surface this process carries is here, parsed"
            );
            let package = compiled(
                "[[resources]]\nkind = \"test.built\"\nlabel = \"Built\"\nversion = 1\n",
            );
            register_package("test.built-in", package.as_bytes());
            register_built_in("test.built-in", BUILT_JSON);
            assert_eq!(
                bytes_of("test.built-in"),
                Some(package.as_bytes()),
                "the package's stays"
            );
        }

        phase a_package_naming_a_workspace_record_the_system_keeps_declares_its_own_kinds;
        {
            const APP: &str = "test.system-beside-own";
            // A package naming the workspace's emoji beside its own kind, as the tilolang host
            // names the record of the app that keeps it.
            let file = compiled(
                "[[resources]]\nkind = \"workspace.emoji\"\nlabel = \"Emoji\"\nversion = 1\n\n[[resources]]\nkind = \"test.system-beside-own.kind\"\nlabel = \"Own\"\nversion = 1\n",
            );
            let parsed =
                crate::surface::SurfaceFile::compiled(file.as_bytes()).expect("the compiled form");
            let owner = crate::WORKSPACE_DOCUMENTS
                .iter()
                .find(|kept| kept.kind == "workspace.emoji")
                .expect("the emoji is a record the system keeps")
                .app;
            for resource in parsed
                .resources
                .into_iter()
                .filter(|resource| resource.kind == "workspace.emoji")
            {
                Surfaces::process().declare_system(owner, resource);
            }
            register_package(APP, file.as_bytes());
            assert_eq!(
                Surfaces::process().kinds_of(APP),
                ["test.system-beside-own.kind"],
                "the system's declaration from its type judges the emoji, never the package's copy"
            );
            assert!(
                Surfaces::process().keeps_system("workspace.emoji"),
                "the system's emoji stays declared"
            );
            assert!(
                hash_of(APP).is_some(),
                "the package's surface still decides the changes that name it"
            );
        }

        phase a_package_declaring_a_platform_verb_names_none;
        {
            const APP: &str = "test.platform-verb";
            // An action an app gives the name of a verb the platform writes under would write
            // past its own surface's write set: the surface is refused, and the app's records
            // with it.
            let file = compiled(
                "[[resources]]\nkind = \"test.platform-verb.kind\"\nlabel = \"Own\"\nversion = 1\n\n[[resources.verbs]]\nid = \"$undo\"\nkind = \"undoable\"\n",
            );
            register_package(APP, file.as_bytes());
            assert!(
                hash_of(APP).is_none(),
                "a package declaring the platform's own verb is refused"
            );
            assert!(
                bytes_of(APP).is_none(),
                "and none of its surface is held here"
            );
        }
    }
}
