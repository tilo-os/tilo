//! Packages compiled from source, and replicas of one workspace that run them.

use std::hash::{Hash as _, Hasher as _};
use std::path::Path;
use std::rc::Rc;

use tilo_resource_store::LocalPort;
use tilolang_runtime::delegate::{Invocation, Invoked, Invoker};
use tilolang_runtime::meta::Meta;
use tilolang_runtime::value::Value;
use tilolang_runtime::{Actor, ResourceRef, UiNode, ViewInstance};
use tilolang_tilo::action::DynAction;
use tilolang_tilo::host::{Host, Package};
use tilolang_tilo::publish::PlanRequest;
use tilolang_tilo::resources::{ResourceStore, Watch};

pub use tilolang_tilo::fixtures::*;

/// Who acts in a test: a person by their id, or any actor.
pub trait AsActor {
    fn actor(&self) -> Actor;
}

impl AsActor for str {
    fn actor(&self) -> Actor {
        tilolang_runtime::ids::MemberId::person(self).into()
    }
}

impl AsActor for Actor {
    fn actor(&self) -> Actor {
        self.clone()
    }
}

/// One member's machine's resources: the store a replica's host writes into. A clone is a copy
/// of it, as a fork of the workspace on another device is: what one writes after reaches the
/// other only by [`Replica::sync_with`].
pub struct Workspace(Rc<LocalPort>);

impl Workspace {
    /// An empty workspace.
    #[must_use]
    pub fn new() -> Self {
        Self(Rc::new(LocalPort::in_memory()))
    }

    /// A copy of every document this workspace holds, as another device holds it.
    #[must_use]
    pub fn fork(&self) -> Self {
        let copy = Self::new();
        copy.take_in(self);
        copy
    }

    /// Take in every document `other` holds, as sync does: each merged into this one's own.
    /// Whether anything changed here.
    pub fn take_in(&self, other: &Self) -> bool {
        self.take_in_as(other, None, None)
    }

    /// As [`Self::take_in`], on a device of `person` when one is named, whose role in the
    /// workspace is `role`: a document sealed to readers they are not among reaches it, but its
    /// keys do not, so it opens none of it. A set naming a role is theirs while their role
    /// includes it, as its key group follows the workspace's governance.
    pub fn take_in_as(
        &self,
        other: &Self,
        person: Option<&str>,
        role: Option<tilo_action_policy::Role>,
    ) -> bool {
        // A document opens by the reader set its id names (a record's content names it too):
        // every member's, or one of the sets the person is among.
        let among = |readers: &str, person: &str| {
            let (named, people) = match readers.strip_prefix(collab_types::ROLE_READERS) {
                Some(rest) => {
                    let (named, people) = rest.split_once(',').unwrap_or((rest, ""));
                    (tilo_action_policy::Role::parse(named), people)
                }
                None => (None, readers),
            };
            people.split(',').any(|reader| reader == person)
                || named
                    .zip(role)
                    .is_some_and(|(named, held)| held.includes(named))
        };
        let theirs: std::collections::BTreeSet<String> = other
            .0
            .documents()
            .iter()
            .filter_map(|doc| other.0.readers(doc))
            .filter(|readers| person.is_some_and(|person| among(readers, person)))
            .map(|readers| collab_types::reader_set_name(&readers))
            .collect();
        let opens = |doc: &str| {
            person.is_none()
                || collab_types::store_document_readers(doc).is_none_or(|named| {
                    named == collab_types::EVERY_MEMBER || theirs.contains(named)
                })
        };
        let mut changed = false;
        // A document that stays on its device is never offered to another.
        for doc in other
            .0
            .documents()
            .into_iter()
            .filter(|doc| opens(doc) && !collab_types::stays_on_device(doc))
        {
            if let Some(bytes) = other.0.save(&doc) {
                changed |= self.0.merge(&doc, &bytes).unwrap();
            }
        }
        changed
    }

    /// Take in the store documents of `other` that keep the records `docs` (as a watch names
    /// them) and what is in them, as a share of those records between two workspaces does:
    /// nothing else of `other`'s travels. Whether anything changed here.
    pub fn take_in_docs(&self, other: &Self, docs: &std::collections::BTreeSet<String>) -> bool {
        // A store document is `<readers>/<owner>#<n>`, holding the records in `owner`, or
        // `<readers>/<kind>/<id>~<n>`, holding the content of the record `id`.
        let keeps = |doc: &str| {
            let held = collab_types::touch::content_resource(doc)
                .map(|(_, id)| id)
                .or_else(|| {
                    let (_, placed) = doc.split_once('/')?;
                    Some(placed.rsplit_once('#')?.0.to_owned())
                });
            held.is_some_and(|held| {
                docs.iter().any(|record| {
                    held.strip_prefix(record.as_str())
                        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
                })
            })
        };
        let mut changed = false;
        for doc in other.0.documents().into_iter().filter(|doc| keeps(doc)) {
            if let Some(bytes) = other.0.save(&doc) {
                changed |= self.0.merge(&doc, &bytes).unwrap();
            }
        }
        changed
    }

    /// Say which surface this workspace's store holds it running `app` with, or that it runs no
    /// version of it: what an app's host reads to decide whether to drop a retired field yet.
    pub fn set_running_surface(&self, app: &str, surface: Option<[u8; 32]>) {
        self.0.set_running_surface(app, surface);
    }

    /// The store answering `command` as this device's person reads it.
    pub fn command(
        &self,
        command: collab_types::store::wire::Command,
    ) -> collab_types::store::wire::Reply {
        tilolang_tilo::resources::Port::command(&*self.0, command).unwrap()
    }

    /// The documents this workspace holds.
    #[must_use]
    pub fn documents(&self) -> Vec<String> {
        self.0.documents()
    }

    /// The store this workspace is, as a test that stands something between it and a host
    /// reaches it.
    #[must_use]
    pub fn port(&self) -> Rc<LocalPort> {
        Rc::clone(&self.0)
    }

    /// The store over this workspace, as a host opens it.
    #[must_use]
    pub fn store(&self) -> ResourceStore {
        ResourceStore::new(Rc::clone(&self.0) as Rc<dyn tilo_resource_store::Port>)
    }
}

impl Default for Workspace {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for Workspace {
    fn clone(&self) -> Self {
        self.fork()
    }
}

/// The host's dispatch in these tests: a call that needs a person's yes waits as its own
/// record, named in the order it was asked (`call-1`, `call-2`, ...), and no other call is sent
/// here, since every package is loaded as the host's own.
#[derive(Default)]
struct Dispatch(std::cell::Cell<usize>);

impl Invoker for Dispatch {
    fn invoke(&self, invocation: &Invocation) -> Invoked {
        match invocation {
            Invocation::Action { asks: true, .. } => {
                let asked = self.0.get().saturating_add(1);
                self.0.set(asked);
                Invoked::Pending(format!("call-{asked}"))
            }
            _ => Invoked::Refused("this test host runs no call unasked".to_owned()),
        }
    }
}

/// The packages `packages` compile to, in order, from the run's cache where it holds them, else
/// compiled now and kept there.
///
/// Nextest starts a process for each test, so without the cache every test compiled the same app
/// sources again. The cache stands under the build tree's temporary directory and is named by the
/// sources, the ids and the program that compiles them, so another build's entries are never read.
pub(crate) fn load_packages(host: &Host, packages: &[(&str, &str)]) -> Vec<Package> {
    compiled_packages(packages)
        .iter()
        .map(|compiled| host.load_compiled(compiled).expect("the package loads"))
        .collect()
}

/// Migration receipts open Browser's saved data in the same workspace.
pub(crate) fn load_migrations(host: &Host) -> Package {
    let mut imports = fleet_published().clone();
    imports.extend(load_packages(host, BROWSER_SET).into_iter().map(|p| p.meta));
    let app = compiled_package("migrate", &imports);
    let installed = host.load_compiled(&app).unwrap();
    tilolang_tilo::platform::load(host.runtime(), &app.meta.uses);
    installed
}

/// Load `source` (`ids`) into `host` as an app's fixture loads it: compiled against
/// [`imports_for`], the platform's packages, the fleet's packages it `use`s, and what the host
/// already holds.
pub fn load_source(host: &Host, source: &str, ids: &str) {
    let ids = tilolang::IdsLock::parse(ids).expect("a package's ids parse");
    let provided: Vec<tilolang::PackageMeta> = host
        .packages()
        .iter()
        .map(|package| package.meta.clone())
        .collect();
    let imports = imports_for(source, &provided);
    let compiled = tilolang::compile_package(source, &ids, &imports)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    host.load_compiled(&compiled).expect("the package loads");
}

fn compiled_packages(packages: &[(&str, &str)]) -> Vec<tilolang::Compiled> {
    if packages.is_empty() {
        return Vec::new();
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("tilolang-tilo-compiled");
    let file = dir.join(format!("{}.bin", compiled_key(packages)));
    if let Some(compiled) = read_compiled(&file, packages.len()) {
        return compiled;
    }
    // A package that imports another fleet app (Calendar draws Settings' accounts pane) compiles
    // that app from its own directory as `build` does; what it compiles to reads sources outside
    // this list, so the set is kept for this process only, never in the build's cache. A set
    // whose app gains such an import changes the sources the key is made from, so no entry in
    // the cache was made from what it reads now.
    if !fleet_imports(packages).is_empty() {
        return in_process_compiled(packages);
    }
    let compiled = compile_packages(packages);
    std::fs::create_dir_all(&dir).expect("a directory for the compiled packages");
    write_compiled(&file, &compiled);
    compiled
}

/// [`compile_packages`] of `packages`, compiled once a process: a set that reads the fleet's
/// sources holds what it compiled to while the test runs, as the disk cache does across runs.
fn in_process_compiled(packages: &[(&str, &str)]) -> Vec<tilolang::Compiled> {
    static COMPILED: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Vec<tilolang::Compiled>>>,
    > = std::sync::OnceLock::new();
    let key = compiled_key(packages);
    let cache = COMPILED.get_or_init(Default::default);
    if let Some(compiled) = cache.lock().expect("the compiled sets").get(&key) {
        return compiled.clone();
    }
    let compiled = compile_packages(packages);
    cache
        .lock()
        .expect("the compiled sets")
        .insert(key, compiled.clone());
    compiled
}

/// What a compiled set is made from: the ordered sources and ids, and the program that compiles
/// them (this test binary), so two builds share an entry only where they would compile the same.
fn compiled_key(packages: &[(&str, &str)]) -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let program = std::env::current_exe().expect("this test's program");
    let compiled = std::fs::metadata(&program).expect("this test's program reads");
    program.hash(&mut hasher);
    compiled.len().hash(&mut hasher);
    compiled.modified().ok().hash(&mut hasher);
    "compiled-set-v2".hash(&mut hasher);
    for (source, ids) in packages {
        source.hash(&mut hasher);
        ids.hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// The packages `source` compiles against: the platform's packages it names, the fleet's
/// packages it `use`s (each built from its directory as `build` builds them), and `provided`
/// (the packages loaded or compiled before it).
fn imports_for(source: &str, provided: &[tilolang::PackageMeta]) -> Vec<tilolang::PackageMeta> {
    let mut imports = tilolang_tilo::platform::named_platform_packages(source)
        .expect("the platform's packages read");
    let mut pushed: std::collections::BTreeSet<String> =
        imports.iter().map(|package| package.app.clone()).collect();
    // What a package may not import here: what is already given, and the package being compiled,
    // which is never also given to itself.
    let mut known = pushed.clone();
    known.extend(provided.iter().map(|package| package.app.clone()));
    known.extend(tilolang::PackageSource::single(source).header().0);
    let mut fleet = false;
    let fleet_apps = fleet_apps();
    for app in used_apps(source) {
        // A `use` of anything but a fleet app's own directory is the platform's, another listed
        // package's, or a name a package was published under before: the compiler resolves it
        // from what it is given, never by building a directory here.
        if known.contains(&app) || !fleet_apps.contains_key(&app) {
            continue;
        }
        for meta in fleet_metas(&app) {
            if known.insert(meta.app.clone()) {
                imports.push(meta);
                fleet = true;
            }
        }
    }
    if fleet {
        // A fleet package's template views expand where they are called, reading the platform's
        // packages it uses and the native apps beside it: give this compile those too, as `build`
        // does when it bundles the package.
        for meta in fleet_published() {
            if known.insert(meta.app.clone()) {
                imports.push(meta.clone());
            }
        }
    }
    for meta in provided {
        if pushed.insert(meta.app.clone()) {
            imports.push(meta.clone());
        }
    }
    imports
}

/// `packages` compiled against [`imports_for`] each, and the ones before them, as `build` builds
/// a package and the packages it uses: the order the host loads them in. An app's fixture loads
/// whatever the app imports.
fn compile_packages(packages: &[(&str, &str)]) -> Vec<tilolang::Compiled> {
    let mut compiled: Vec<tilolang::Compiled> = Vec::with_capacity(packages.len());
    for (source, ids) in packages {
        let ids = tilolang::IdsLock::parse(ids).expect("a package's ids parse");
        let provided: Vec<tilolang::PackageMeta> = compiled
            .iter()
            .map(|package| package.meta.clone())
            .collect();
        let imports = imports_for(source, &provided);
        compiled.push(
            tilolang::compile_package(source, &ids, &imports)
                .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}")),
        );
    }
    compiled
}

/// The apps `source` names with `use`.
fn used_apps(source: &str) -> Vec<String> {
    tilolang::parser::parse_module(source)
        .0
        .map(|module| {
            module
                .items
                .into_iter()
                .filter_map(|item| match item {
                    tilolang::ast::Item::Use(used) => Some(used.app),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default()
}

/// The fleet apps among `packages`' `use`s that neither the platform nor another of `packages`
/// provides: the packages `build` would compile from their directories for them.
fn fleet_imports(packages: &[(&str, &str)]) -> Vec<String> {
    let listed: Vec<String> = packages
        .iter()
        .filter_map(|(source, _)| tilolang::PackageSource::single(source).header().0)
        .collect();
    let fleet = fleet_apps();
    let mut missing: Vec<String> = Vec::new();
    for (source, _) in packages {
        for app in used_apps(source) {
            if listed.contains(&app) || missing.contains(&app) || !fleet.contains_key(&app) {
                continue;
            }
            missing.push(app);
        }
    }
    missing
}

/// The app id each directory of the fleet (`apps/tl`) declares, and the directory it stands in.
fn fleet_apps() -> &'static std::collections::BTreeMap<String, std::path::PathBuf> {
    static APPS: std::sync::OnceLock<std::collections::BTreeMap<String, std::path::PathBuf>> =
        std::sync::OnceLock::new();
    APPS.get_or_init(|| {
        let mut apps = std::collections::BTreeMap::new();
        let Ok(dirs) = std::fs::read_dir(fleet_dir()) else {
            return apps;
        };
        let mut dirs: Vec<std::path::PathBuf> =
            dirs.filter_map(Result::ok).map(|dir| dir.path()).collect();
        dirs.sort();
        for dir in dirs.into_iter().filter(|dir| dir.is_dir()) {
            let Ok(text) = std::fs::read_to_string(dir.join("fleet.json")) else {
                continue;
            };
            let Ok(app) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            if let Some(id) = app.get("id").and_then(serde_json::Value::as_str) {
                apps.insert(id.to_owned(), dir);
            }
        }
        apps
    })
}

fn fleet_dir() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl")
}

/// The platform's packages and the fleet's native apps beside it: what a fleet package compiles
/// against before the fleet's own packages it `use`s.
pub fn fleet_published() -> &'static Vec<tilolang::PackageMeta> {
    static PUBLISHED: std::sync::OnceLock<Vec<tilolang::PackageMeta>> = std::sync::OnceLock::new();
    PUBLISHED.get_or_init(|| {
        tilolang_tilo::platform::published_packages(std::slice::from_ref(&fleet_dir()))
            .expect("the platform's packages read")
    })
}

/// The packages the fleet app `app` and the packages it `use`s compile to, dependencies first:
/// each from its directory among the fleet, as `build` compiles them. Kept for the process.
fn fleet_metas(app: &str) -> Vec<tilolang::PackageMeta> {
    static METAS: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<String, Vec<tilolang::PackageMeta>>>,
    > = std::sync::OnceLock::new();
    let cache = METAS.get_or_init(Default::default);
    if let Some(metas) = cache.lock().expect("the fleet's packages").get(app) {
        return metas.clone();
    }
    let dir = fleet_apps()
        .get(app)
        .unwrap_or_else(|| panic!("the fleet publishes no app {app}"))
        .clone();
    let dirs = tilolang::source::dependency_order_with(
        &dir,
        std::slice::from_ref(&fleet_dir()),
        &tilolang::source::apps_of(fleet_published()),
    )
    .unwrap_or_else(|why| panic!("{app}: {why}"));
    let metas: Vec<tilolang::PackageMeta> =
        tilolang::source::compile_dirs(&dirs, fleet_published(), &mut tilolang::SeededEntropy(0))
            .unwrap_or_else(|why| panic!("{app}: {why}"))
            .into_iter()
            .map(|package| package.compiled.meta)
            .collect();
    cache
        .lock()
        .expect("the fleet's packages")
        .insert(app.to_owned(), metas.clone());
    metas
}

/// A package's metadata as the cache writes it: the metadata section leaves the words a build
/// reads and the actions a view reaches out, so they travel beside it as JSON fields the metadata
/// itself declares neither, and are put back on the way in.
fn meta_json(meta: &tilolang::PackageMeta) -> Vec<u8> {
    let mut value = serde_json::to_value(meta).expect("a package's metadata writes");
    if let Some(fields) = value.as_object_mut() {
        fields.insert(
            "words".to_owned(),
            serde_json::to_value(&meta.words).expect("a package's words write"),
        );
        let reaches: Vec<&Vec<tilolang::meta::Reach>> =
            meta.views.iter().map(|view| &view.reaches).collect();
        fields.insert(
            "reaches".to_owned(),
            serde_json::to_value(reaches).expect("a view's actions write"),
        );
    }
    serde_json::to_vec(&value).expect("a package's metadata writes")
}

/// [`meta_json`] read back: the metadata, with the words and each view's reached actions the
/// metadata section left out restored.
fn meta_from_json(bytes: &[u8]) -> Option<tilolang::PackageMeta> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let words = value
        .get("words")
        .and_then(|words| serde_json::from_value(words.clone()).ok())
        .unwrap_or_default();
    let reaches: Vec<Vec<tilolang::meta::Reach>> = value
        .get("reaches")
        .and_then(|reached| serde_json::from_value(reached.clone()).ok())
        .unwrap_or_default();
    let mut meta: tilolang::PackageMeta = serde_json::from_value(value).ok()?;
    meta.words = words;
    if reaches.len() == meta.views.len() {
        for (view, reached) in meta.views.iter_mut().zip(reaches) {
            view.reaches = reached;
        }
    }
    Some(meta)
}

/// Write `compiled` to `file`: each package's module, its metadata as JSON, and its ids lock.
fn write_compiled(file: &Path, compiled: &[tilolang::Compiled]) {
    let mut bytes = Vec::new();
    for package in compiled {
        let meta = meta_json(&package.meta);
        for part in [&package.wasm, &meta, package.ids.to_text().as_bytes()] {
            bytes.extend_from_slice(
                &u64::try_from(part.len())
                    .expect("a part fits")
                    .to_le_bytes(),
            );
            bytes.extend_from_slice(part);
        }
    }
    // Parallel tests in one process can compile the same missing entry.
    // Publish only a complete file, with a private staging path per writer.
    let staging = tempfile::NamedTempFile::new_in(file.parent().expect("a cache directory"))
        .expect("a private package file");
    std::io::Write::write_all(&mut staging.as_file(), &bytes).expect("the compiled packages write");
    staging
        .persist(file)
        .expect("the compiled packages are kept");
}

/// [`write_compiled`] read back, for `count` packages: `None` where the file is absent, short, or
/// holds what this build cannot read.
fn read_compiled(file: &Path, count: usize) -> Option<Vec<tilolang::Compiled>> {
    let bytes = std::fs::read(file).ok()?;
    let mut at = 0usize;
    let mut compiled = Vec::with_capacity(count);
    for _ in 0..count {
        let wasm = take(&bytes, &mut at)?;
        let meta = take(&bytes, &mut at)?;
        let ids = take(&bytes, &mut at)?;
        compiled.push(tilolang::Compiled {
            wasm: wasm.to_vec(),
            meta: meta_from_json(meta)?,
            ids: tilolang::IdsLock::parse(std::str::from_utf8(ids).ok()?).ok()?,
        });
    }
    (at == bytes.len()).then_some(compiled)
}

fn take<'a>(bytes: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
    let end = (*at).checked_add(8)?;
    let length: &[u8; 8] = bytes.get(*at..end)?.try_into().ok()?;
    let len = usize::try_from(u64::from_le_bytes(*length)).ok()?;
    let start = end;
    let end = start.checked_add(len)?;
    let part = bytes.get(start..end)?;
    *at = end;
    Some(part)
}

/// A store that answers every read as on its way while it is stalled, as a workspace's store that
/// has not answered yet does, and takes no write.
pub struct Down {
    port: Rc<LocalPort>,
    pub stalled: std::cell::Cell<bool>,
}

impl Down {
    /// `port`, answering while it is up.
    #[must_use]
    pub fn new(port: Rc<LocalPort>) -> Self {
        Self {
            port,
            stalled: std::cell::Cell::new(false),
        }
    }
}

impl tilo_resource_store::Port for Down {
    fn command(
        &self,
        command: collab_types::store::wire::Command,
    ) -> Result<collab_types::store::wire::Reply, String> {
        use collab_types::store::wire::{Command, Reply};
        if self.stalled.get() {
            return match command {
                Command::Get { .. }
                | Command::Query(_)
                | Command::Count { .. }
                | Command::KindOf { .. }
                | Command::Content { .. }
                | Command::Versions { .. } => Ok(Reply::Pending),
                _ => Err("the workspace's store has not answered yet".to_owned()),
            };
        }
        tilo_resource_store::Port::command(&*self.port, command)
    }

    fn declare(&self, schema: tilo_resource_store::Schema) {
        tilo_resource_store::Port::declare(&*self.port, schema);
    }

    fn set_record_reader(&self, reader: std::sync::Arc<dyn tilo_resource_store::RecordReader>) {
        tilo_resource_store::Port::set_record_reader(&*self.port, reader);
    }
}

/// Install the names a replica's views read, as a window's instance does: the workspace's members
/// as its host last read them, and otherwise what the session's catalogue names (a sample person
/// or agent a scenario declared, an app, a bot, an automation). A person's root key no record
/// names stays unnamed. The names hold the host weakly, as a window's do, so they never keep it
/// after the replica ends; `names` is kept by the replica for that.
fn install_names(host: &Host) -> Rc<std::cell::RefCell<Option<Host>>> {
    let names: Rc<std::cell::RefCell<Option<Host>>> = Rc::default();
    host.runtime()
        .set_name_host(tilolang_tilo::names::HostNames::new(
            Rc::new(tilolang_tilo::names::Installed),
            &names,
        ));
    *names.borrow_mut() = Some(host.clone());
    names
}

/// One member's machine: a copy of the workspace and a host over it.
pub struct Replica {
    pub name: String,
    /// The person's role in the workspace, which decides the reader sets naming a role that
    /// this replica opens: none until a test gives one ([`Self::hold`]).
    role: std::cell::Cell<Option<tilo_action_policy::Role>>,
    pub doc: Workspace,
    pub host: Host,
    /// What moved in the store since [`Self::commit`] last looked.
    watch: Watch,
    /// The host [`install_names`] named the replica's views by, held so the names reach it.
    _names: Rc<std::cell::RefCell<Option<Host>>>,
}

impl Replica {
    /// A replica of `doc` for `name`, with `packages` (source and ids lock) loaded.
    pub fn new(name: &str, doc: Workspace, packages: &[(&str, &str)]) -> (Self, Vec<Package>) {
        Self::access(name, doc, packages, None)
    }

    /// As [`Self::new`], deciding what the runtime invokes by `access`, the person's access
    /// in the workspace; without one, the API decides the person's own part.
    pub fn access(
        name: &str,
        doc: Workspace,
        packages: &[(&str, &str)],
        access: Option<tilo_action_policy::MemberAccess>,
    ) -> (Self, Vec<Package>) {
        Self::following(name, doc, packages, move || access.clone())
    }

    /// A replica of `doc` for `name` running as the device `device`: the device whose roots a
    /// package keeps one of its own for (`device root readings: Readings`) it reads and writes.
    pub fn on_device(
        name: &str,
        device: &str,
        doc: Workspace,
        packages: &[(&str, &str)],
    ) -> (Self, Vec<Package>) {
        let store = doc.store();
        let watch = store.watch();
        let host = Host::open(
            store,
            Actor::from(tilolang_tilo::runtime::ids::MemberId::person(name)),
            Some(device),
            || None,
        )
        .unwrap();
        host.runtime().set_foreign_invoker(Dispatch::default());
        let names = install_names(&host);
        let loaded = load_packages(&host, packages);
        let _ = watch.take();
        (
            Self {
                name: name.to_owned(),
                role: std::cell::Cell::new(None),
                doc,
                host,
                watch,
                _names: names,
            },
            loaded,
        )
    }

    /// As [`Self::access`], deciding by what `access` answers when the host asks: the access the
    /// person has now, which a test may change.
    pub fn following(
        name: &str,
        doc: Workspace,
        packages: &[(&str, &str)],
        access: impl Fn() -> Option<tilo_action_policy::MemberAccess> + 'static,
    ) -> (Self, Vec<Package>) {
        let store = doc.store();
        let watch = store.watch();
        let policy = access().map(|access| access.policy);
        let host = Host::open(
            store,
            Actor::from(tilolang_tilo::runtime::ids::MemberId::person(name)),
            None,
            access,
        )
        .unwrap();
        if let Some(policy) = policy {
            stage_people(&host, &policy);
        }
        host.runtime().set_foreign_invoker(Dispatch::default());
        let names = install_names(&host);
        let loaded = load_packages(&host, packages);
        let _ = watch.take();
        (
            Self {
                name: name.to_owned(),
                role: std::cell::Cell::new(None),
                doc,
                host,
                watch,
                _names: names,
            },
            loaded,
        )
    }

    /// Give this replica's person `role` in the workspace, as its governance would: from now on
    /// it opens what a reader set naming a role its role includes is sealed to.
    pub fn hold(&self, role: tilo_action_policy::Role) {
        self.role.set(Some(role));
    }

    /// A second replica of this one's workspace, for `name`, running the same packages.
    pub fn fork(&self, name: &str, packages: &[(&str, &str)]) -> Self {
        Self::new(name, self.doc.fork(), packages).0
    }

    /// Carry out the action `request` plans, as this replica's person: what the API does when
    /// it is invoked. The action it ran.
    pub fn carry_out(&self, request: &PlanRequest<'_>) -> Result<DynAction, String> {
        let actor = self.host.viewer().clone();
        let host = &self.host;
        let action = host.carrying_out(&actor, || host.plan(request))?;
        if let Some(refused) = host.store().take_refusal() {
            return Err(refused);
        }
        Ok(action)
    }

    /// How many documents the runtime wrote in since the last call: its writes go to the store
    /// as it makes them, so this only says what they were. A document whose resources only
    /// heard that something now links to them was not written in.
    pub fn commit(&self) -> usize {
        if let Some(refused) = self.host.store().take_refusal() {
            panic!("the store refused a write: {refused}");
        }
        let moved = self.watch.take();
        moved
            .docs
            .iter()
            .filter(|doc| {
                moved.fields.get(*doc).is_none_or(|fields| {
                    fields
                        .iter()
                        .any(|(_, field)| field != tilolang_runtime::store::LINKS)
                })
            })
            .count()
    }

    /// Exchange every change with `other`, as sync does.
    pub fn sync_with(&self, other: &Self) {
        self.send_to(other);
        other.send_to(self);
    }

    /// Hand this replica's changes to `other`, as a sync does from one side: the order two
    /// replicas receive each other's changes in is theirs, so what they read must not depend
    /// on it.
    pub fn send_to(&self, other: &Self) {
        if other
            .doc
            .take_in_as(&self.doc, Some(&other.name), other.role.get())
        {
            other.host.store().moved();
            let _ = other.watch.take();
        }
    }

    /// Hand this replica's documents `docs` to `other`, as a share of those records between two
    /// workspaces does: nothing else of this one's travels.
    pub fn send_docs_to(&self, other: &Self, docs: &std::collections::BTreeSet<String>) {
        if other.doc.take_in_docs(&self.doc, docs) {
            other.host.store().moved();
            let _ = other.watch.take();
        }
    }

    /// Run `app`'s action `action` with `args` as this replica's person, and what it answered.
    /// Panics when the action is not declared or does not finish.
    pub fn call(&self, app: &str, action: &str, args: Vec<Value>) -> Value {
        self.call_as(self.name.as_str(), app, action, args)
    }

    /// As [`Self::call`], with `who` acting.
    pub fn call_as(
        &self,
        who: &(impl AsActor + ?Sized),
        app: &str,
        action: &str,
        args: Vec<Value>,
    ) -> Value {
        let meta = self.host.package(app).expect("the app is loaded").meta;
        let id = action_id(&meta, action);
        match self
            .host
            .runtime()
            .invoke_action(&who.actor(), (id.as_str(), args))
        {
            Ok(tilolang_runtime::InvokeOutcome::Done(value)) => value,
            other => panic!("{action}: {other:?}"),
        }
    }

    /// Open the `main` view of `app`.
    pub fn view(&self, app: &str) -> ViewInstance {
        self.host.open_main(app).unwrap()
    }

    /// The root resource of `app`.
    pub fn root(&self, app: &str) -> ResourceRef {
        self.host.root_of(app).unwrap()
    }

    /// The id of the view `name` of `app`, as this replica's host draws it.
    pub fn view_id(&self, app: &str, name: &str) -> String {
        self.host
            .package(app)
            .unwrap_or_else(|| panic!("{app} is loaded"))
            .meta
            .views
            .iter()
            .find(|view| view.name == name)
            .unwrap_or_else(|| panic!("the view {name}"))
            .id
            .clone()
    }

    /// The field `field` (by name or id) of `at` as the runtime reads it now.
    pub fn read(&self, at: &ResourceRef, field: &str) -> Value {
        self.host.runtime().read(at, field).unwrap()
    }
}

impl Replica {
    /// A replica of `doc` for `name` whose host `host` runs, as a test that builds the host
    /// itself does.
    pub fn with_host(name: &str, doc: Workspace, host: Host) -> Self {
        let watch = host.store().watch();
        let _ = watch.take();
        let names = install_names(&host);
        Self {
            name: name.to_owned(),
            role: std::cell::Cell::new(None),
            doc,
            host,
            watch,
            _names: names,
        }
    }

    /// Carry out the action `action_id` of `app` on `resource` (when the action has one) as this
    /// replica's person, with `args` by parameter name, made from `from` when one is given.
    pub fn carry(
        &self,
        app: &str,
        kind: &str,
        action_id: &str,
        resource: Option<&str>,
        args: &serde_json::Map<String, serde_json::Value>,
        caller: Option<&tilolang_tilo::publish::Caller>,
        from: Option<&ResourceRef>,
    ) -> Result<DynAction, String> {
        let request = PlanRequest {
            app,
            kind,
            action_id,
            resource,
            args,
            caller,
            from,
        };
        self.carry_out(&request)
    }

    /// Set the field `field` (a field id) of `at` to `value`, as the control bound to it in the
    /// resource's own view does when the person edits it.
    pub fn edit(&self, at: &ResourceRef, field: &str, value: &Value) {
        let view = self.host.open_resource(at, None).unwrap();
        let key = bound_key(&view, field);
        view.edit(&key, value).unwrap();
    }

    /// The versions of the resource `at`, oldest first, as the store keeps them.
    pub fn versions(&self, at: &ResourceRef) -> Vec<tilolang_runtime::store::Version> {
        use tilolang_runtime::store::Store as _;
        self.host.store().versions(at).unwrap()
    }

    /// Take back the last change written here, as the window's undo does: as the person at it.
    pub fn undo_last(&self) -> bool {
        self.host
            .store()
            .undo_last(Some(&tilolang_tilo::personal::actor(&self.name)))
            .unwrap()
    }
}

/// A place as a sidebar draws it, the shape its tests read: its label, and the count the
/// sidebar itself works out for the places it counts.
pub type ShownPlace = (String, Option<i64>);

/// A heading of a sidebar with the places under it, in the order they stand.
pub type ShownSection = (String, Vec<ShownPlace>);

/// The places a sidebar node holds, in the order the tree stands them: each place's label and
/// the count it shows, where its filter asks for one.
pub fn places_in(node: &UiNode) -> Vec<ShownPlace> {
    nodes(node)
        .into_iter()
        .filter(|node| node.kind == "ui.NavItem")
        .filter_map(|node| match node.props.get("label") {
            Some(Value::Text(label)) => {
                let count = match node.props.get("count") {
                    Some(Value::Int(count)) => Some(*count),
                    _ => None,
                };
                Some((label.clone(), count))
            }
            _ => None,
        })
        .collect()
}

/// The headings of a sidebar with their places, in the order the tree stands them.
pub fn sections(node: &UiNode) -> Vec<ShownSection> {
    node.of_kind("ui.NavSection")
        .into_iter()
        .map(|section| {
            let title = match section.props.get("title") {
                Some(Value::Text(title)) => title.clone(),
                other => panic!("a section is headed: {other:?}"),
            };
            (title, places_in(section))
        })
        .collect()
}

/// Every node of a drawn tree, depth first, `node` itself included: what a test reads the
/// drawn view through, whether it looks for a kind, a prop or every text.
pub fn nodes(node: &UiNode) -> Vec<&UiNode> {
    let mut out = Vec::new();
    let mut at = vec![node];
    while let Some(node) = at.pop() {
        out.push(node);
        at.extend(node.children.iter().rev());
    }
    out
}

/// The platform's authority for the person `me`, with no workspace: the code's authorship decides.
pub fn solo() -> tilolang_tilo::authority::TiloAuthority {
    tilolang_tilo::authority::TiloAuthority::new(person("me"), || None)
}

/// The package `dir` of `apps/tl`, compiled against `metas`.
pub fn compiled_package(dir: &str, metas: &[tilolang::PackageMeta]) -> tilolang::Compiled {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../apps/tl")
        .join(dir);
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    tilolang::compile_package_source(&source, &ids, metas)
        .unwrap_or_else(|diagnostics| panic!("{}: {diagnostics:#?}", dir.display()))
}

/// The pane Settings' root is showing.
pub fn settings_pane(host: &Host) -> String {
    let root = host.root_of("so.tilo.settings").expect("the app's root");
    match host.runtime().read(&root, "pane").expect("a pane") {
        Value::Text(text) => text,
        other => panic!("not text: {other:?}"),
    }
}

/// The text an optional value holds, or `value` itself.
pub fn given(value: Option<&Value>) -> Option<&Value> {
    match value? {
        Value::Opt(inner) => inner.as_deref(),
        value => Some(value),
    }
}

/// Who reacted with each emoji, as the row's reactions show it.
pub fn reactions(row: &UiNode) -> Vec<(String, Vec<Actor>)> {
    let Some(node) = row.first_of_kind("ui.Reactions") else {
        return Vec::new();
    };
    let Some(Value::Map(entries)) = node.props.get("reactions") else {
        panic!("reactions as a map: {:?}", node.props);
    };
    entries
        .iter()
        .map(|(emoji, who)| {
            let Value::List(who) = who else {
                panic!("who reacted, as a set: {who:?}");
            };
            let who = who
                .iter()
                .map(|p| match p {
                    Value::Actor(p) => p.clone(),
                    other => panic!("an actor: {other:?}"),
                })
                .collect();
            (emoji.as_text().unwrap_or_default().to_owned(), who)
        })
        .collect()
}

/// The key of the button in `tree` labelled `label`.
pub fn button(tree: &UiNode, label: &str) -> String {
    tree.of_kind("ui.Button")
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
        .unwrap_or_else(|| panic!("a button labelled {label}"))
        .key
        .clone()
}

/// The key of the list row in `tree` titled `title`.
pub fn row(tree: &UiNode, title: &str) -> String {
    tree.of_kind("ui.ListRow")
        .into_iter()
        .find(|node| node.props.get("title") == Some(&Value::text(title)))
        .unwrap_or_else(|| panic!("a row titled {title}"))
        .key
        .clone()
}

/// The actor of the person `name`.
pub fn person(name: &str) -> Actor {
    Actor::from(tilolang_tilo::runtime::ids::MemberId::person(name))
}

/// The workspace Chat's replica `name` reads: ada owns it, ben moderates and cy edits.
pub fn chat_workspace(name: &str) -> Replica {
    let (replica, _) = Replica::new(name, Workspace::new(), &[CHAT]);
    stage_members(
        &replica.host,
        vec![
            tilolang_runtime::members::Member::person("ada", tilo_action_policy::Role::Owner),
            tilolang_runtime::members::Member::person("ben", tilo_action_policy::Role::Moderator),
            tilolang_runtime::members::Member::person("cy", tilo_action_policy::Role::Editor),
        ],
        None,
    );
    replica.commit();
    replica
}

/// Open `at` the way the system does: its type's `opened action` as the replica's person, then
/// its window.
pub fn open_at(r: &Replica, at: &ResourceRef) -> ViewInstance {
    if let Some(action) = r.host.runtime().opened_action(&at.ty) {
        match r
            .host
            .runtime()
            .invoke_action(
                &person(&r.name),
                (action.as_str(), vec![Value::resource(at)]),
            )
            .unwrap()
        {
            tilolang_runtime::InvokeOutcome::Done(_) => {}
            other => panic!("opening {at:?}: {other:?}"),
        }
    }
    r.host.open_resource(at, None).unwrap()
}

/// The rows a virtual list draws in `view`, as the list builds them.
pub fn rows(view: &mut ViewInstance) -> Vec<UiNode> {
    view.poll_patches().unwrap();
    let list = view
        .tree()
        .first_of_kind("ui.VirtualList")
        .expect("a virtual list")
        .key
        .clone();
    let len = view.list_len(&list).unwrap_or(0);
    (0..len)
        .filter_map(|i| view.row(&list, i).unwrap().cloned())
        .collect()
}

/// The view `name` of the loaded Settings, opened as a window opens it.
pub fn settings_view(host: &Host, name: &str) -> ViewInstance {
    let id = host
        .package("so.tilo.settings")
        .expect("the app is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == name)
        .unwrap_or_else(|| panic!("the app declares the view `{name}`"))
        .id
        .clone();
    let mut view = host
        .runtime()
        .open_view(&person("ada"), &id, Vec::new())
        .unwrap_or_else(|why| panic!("{name} opens: {why}"));
    view.poll_patches().expect("the view draws");
    view
}

/// The view `name` of the loaded Settings opened as the window opens it, on the window's root:
/// a pane that takes the window's own record (`appearance_pane(s)`) reads what the whole window
/// reads, as it does beside the sidebar.
pub fn settings_view_on_root(host: &Host, name: &str) -> ViewInstance {
    let id = host
        .package("so.tilo.settings")
        .expect("the app is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == name)
        .unwrap_or_else(|| panic!("the app declares the view `{name}`"))
        .id
        .clone();
    let root = host.root_of("so.tilo.settings").expect("the app's root");
    let mut view = host
        .runtime()
        .open_view(&person("ada"), &id, vec![Value::resource(&root)])
        .unwrap_or_else(|why| panic!("{name} opens: {why}"));
    view.poll_patches().expect("the view draws");
    view
}

/// Hand `host` the reading `json` of the resource `doc` of `ty`, as the session publishes it.
pub fn reading_at(host: &Host, doc: &str, ty: &str, json: serde_json::Value) {
    reading_of(
        host,
        &ResourceRef::parse_id(doc, ty).expect("a resource id"),
        json,
    );
}

/// [`reading_at`] for the resource `at`.
pub fn reading_of(host: &Host, at: &ResourceRef, json: serde_json::Value) {
    host.runtime()
        .set_reading(at, &json.to_string())
        .unwrap_or_else(|why| panic!("{at:?} is read: {why}"));
}

/// The rich text `text`, as a message or a comment carries it.
pub fn rich(text: &str) -> Value {
    Value::Rich(tilolang_runtime::rich::RichValue::from_text(text))
}

/// Every text `node` and its children show, rich text as its reader writes it.
pub fn texts_of(node: &UiNode) -> Vec<String> {
    nodes(node)
        .into_iter()
        .flat_map(|node| node.props.values())
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            Value::Rich(rich) => Some(rich.written_text()),
            _ => None,
        })
        .collect()
}

/// [`texts_of`] the drawn view shows.
pub fn texts(view: &ViewInstance) -> Vec<String> {
    texts_of(view.tree())
}

/// Every plain text `node` and its children carry: what a test reads where nothing is rich.
pub fn texts_plain(node: &UiNode) -> Vec<String> {
    nodes(node)
        .into_iter()
        .flat_map(|node| node.props.values())
        .filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Every text of the tree `tree`, walked by its children.
pub fn texts_walked(tree: &UiNode) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = vec![tree];
    while let Some(node) = at.pop() {
        out.extend(node.props.values().filter_map(|value| match value {
            Value::Text(text) => Some(text.clone()),
            _ => None,
        }));
        at.extend(node.children.iter());
    }
    out
}

/// Every text the nodes of `view` show under `props`, in tree order.
pub fn texts_props(view: &ViewInstance, props: &[&str]) -> Vec<String> {
    texts_props_held(view, props, false)
}

/// [`texts_props`], the text an optional prop holds included: a described component names its
/// value in an option.
pub fn texts_props_held(view: &ViewInstance, props: &[&str], held: bool) -> Vec<String> {
    fn walk(node: &UiNode, props: &[&str], held: bool, out: &mut Vec<String>) {
        for prop in props {
            match node.props.get(*prop) {
                Some(Value::Text(text)) => out.push(text.clone()),
                Some(Value::Opt(Some(inner))) if held => {
                    if let Value::Text(text) = &**inner {
                        out.push(text.clone());
                    }
                }
                _ => {}
            }
        }
        for child in &node.children {
            walk(child, props, held, out);
        }
    }
    let mut out = Vec::new();
    walk(view.tree(), props, held, &mut out);
    out
}

/// What each text node of `node` and its children say, as a plain text view draws it.
pub fn text_words(node: &UiNode) -> Vec<String> {
    nodes(node)
        .into_iter()
        .filter(|node| node.kind == "text" || node.kind == "ui.Text")
        .filter_map(|node| match node.props.get("value") {
            Some(Value::Text(text)) => Some(text.clone()),
            _ => None,
        })
        .collect()
}

/// Each `ui.Text` of the drawn view and its children, walked by them.
pub fn text_labels(view: &ViewInstance) -> Vec<String> {
    fn walk(node: &UiNode, out: &mut Vec<String>) {
        if node.kind == "ui.Text"
            && let Some(Value::Text(text)) = node.props.get("value")
        {
            out.push(text.clone());
        }
        for child in &node.children {
            walk(child, out);
        }
    }
    let mut out = Vec::new();
    walk(view.tree(), &mut out);
    out
}

/// The key of the control in `view` bound to the field `field` (a field id).
pub fn bound_key(view: &ViewInstance, field: &str) -> String {
    fn find(node: &tilolang_runtime::UiNode, field: &str) -> Option<String> {
        if node
            .binding
            .as_ref()
            .and_then(|binding| binding.field())
            .is_some_and(|(_, bound)| bound == field)
        {
            return Some(node.key.clone());
        }
        node.children.iter().find_map(|child| find(child, field))
    }
    find(view.tree(), field).unwrap_or_else(|| panic!("the view binds {field}"))
}

/// Every control `view` draws that changes something is bound: to the field it edits or the
/// action its press runs, never a handler of its own. What the toolkit's audit of a window asks of
/// its controls.
pub fn every_control_is_bound(view: &ViewInstance) {
    const CONTROLS: &[&str] = &[
        "ui.Button",
        "ui.Checkbox",
        "ui.Chip",
        "ui.Dropdown",
        "ui.EnumField",
        "ui.MenuItem",
        "ui.NumberInput",
        "ui.Slider",
        "ui.TextInput",
        "ui.Toggle",
    ];
    let controls: Vec<&UiNode> = nodes(view.tree())
        .into_iter()
        .filter(|node| CONTROLS.contains(&node.kind.as_str()))
        .collect();
    assert!(
        !controls.is_empty(),
        "the view draws controls: {}",
        drawn(view.tree())
    );
    let loose: Vec<String> = controls
        .iter()
        .filter(|node| node.binding.is_none() && node.events.is_empty())
        .map(|node| format!("{} {}", node.kind, node.key))
        .collect();
    assert!(loose.is_empty(), "bound to nothing: {loose:?}");
}

/// The resource `value` refers to.
pub fn target(value: &Value) -> tilolang_runtime::ResourceRef {
    match value {
        Value::Ref(r) => (*r.target).clone(),
        other => panic!("a resource: {other:?}"),
    }
}

/// The id the action `name` of `meta` is stored and planned by.
pub fn action_id(meta: &Meta, name: &str) -> String {
    meta.actions
        .iter()
        .find(|action| action.name == name)
        .unwrap_or_else(|| panic!("the action `{name}`"))
        .id
        .clone()
}

/// The id the type `ty` of `meta` is stored by.
pub fn type_id(meta: &Meta, ty: &str) -> String {
    meta.types
        .iter()
        .find(|declared| declared.name == ty)
        .map(|declared| declared.id.clone())
        .unwrap()
}

pub fn field_id(meta: &Meta, ty: &str, field: &str) -> String {
    meta.types
        .iter()
        .find(|declared| declared.name == ty)
        .and_then(|declared| declared.fields.iter().find(|f| f.name == field))
        .map(|f| f.id.clone())
        .unwrap()
}

/// The key of the button that adds: the counter's `Increment`, else the first button of a view.
pub fn button_key(view: &ViewInstance) -> String {
    fn plus(node: &tilolang_runtime::UiNode) -> Option<String> {
        if node.kind == "ui.Button"
            && node.props.get("label") == Some(&tilolang_runtime::Value::text("Increment"))
        {
            return Some(node.key.clone());
        }
        node.children.iter().find_map(plus)
    }
    fn find(node: &tilolang_runtime::UiNode) -> Option<String> {
        if node.kind == "ui.Button" {
            return Some(node.key.clone());
        }
        node.children.iter().find_map(find)
    }
    plus(view.tree())
        .or_else(|| find(view.tree()))
        .expect("the view has a button")
}

/// Run the action named `action` of `app` as `who`, with `args`, and answer what it returned.
pub fn call(
    r: &Replica,
    who: &(impl AsActor + ?Sized),
    app: &str,
    action: &str,
    args: Vec<Value>,
) -> Value {
    let meta = r.host.package(app).unwrap().meta;
    let id = meta
        .actions
        .iter()
        .find(|a| a.name == action)
        .unwrap_or_else(|| panic!("no action {action}"))
        .id
        .clone();
    match r
        .host
        .runtime()
        .invoke_action(&who.actor(), (id.as_str(), args))
        .unwrap_or_else(|error| panic!("{app} {action}: {error}"))
    {
        tilolang_runtime::InvokeOutcome::Done(v) => v,
        other => panic!("{action}: {other:?}"),
    }
}

/// What Settings compiles against, as `tilolang check` and `build` find it: the platform's
/// packages, the fleet's native ones beside it (the device's migrations, which its account rows
/// ask), and the fleet's own packages it `use`s compiled as `build` compiles them (Files' access
/// list, a template view whose text travels in the imported package's metadata and expands in
/// Settings' view).
pub fn settings_packages() -> Result<Vec<tilolang::PackageMeta>, String> {
    static PACKAGES: std::sync::OnceLock<Result<Vec<tilolang::PackageMeta>, String>> =
        std::sync::OnceLock::new();
    PACKAGES
        .get_or_init(|| {
            let fleet = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl");
            let mut published =
                tilolang_tilo::platform::published_packages(std::slice::from_ref(&fleet))?;
            let settings = fleet.join("settings");
            let dirs = tilolang::source::dependency_order_with(
                &settings,
                &[],
                &tilolang::source::apps_of(&published),
            )?;
            // The packages before Settings itself, dependencies first: its own source the caller
            // compiles.
            let used = &dirs[..dirs.len().saturating_sub(1)];
            let built = tilolang::source::compile_dirs(
                used,
                &published,
                &mut tilolang::OsEntropy::default(),
            )
            .map_err(|error| error.to_string())?;
            for package in built {
                let meta = package.compiled.meta;
                if !published.iter().any(|known| known.app == meta.app) {
                    published.push(meta);
                }
            }
            Ok(published)
        })
        .clone()
}

/// Hand `host` each of Settings' sections, empty: a host with no session publishes none of
/// them, so a pane that reads a record of one would wait for it forever. A test that exercises
/// a section sets its own reading over this one.
pub fn settings_sections(host: &Host) {
    for (published, ty) in tilolang_tilo::platform::platform_roots() {
        if !(published.starts_with("settings/") || published.contains("/settings/")) {
            continue;
        }
        let Some(root) = ResourceRef::parse_id(&published, ty.as_str()) else {
            continue;
        };
        if let Err(why) = host.runtime().set_reading(&root, "{}") {
            panic!("{published} is read: {why}");
        }
    }
}

/// The roots a view names, as `(published, type)`: the platform's own and the packages the
/// workspace's host keeps for a person (`accounts`, `models`). The shell publishes no reading of
/// the host-kept roots, so it does not name them ([`tilolang_tilo::platform::platform_roots`]);
/// a test that exercises a view reading one sets it here, the way the host answers it.
fn reading_roots() -> Vec<(String, String)> {
    let mut roots = tilolang_tilo::platform::platform_roots();
    let packages =
        tilolang_tilo::platform::platform_packages().expect("the platform's packages read");
    for package in packages {
        for root in package.named_roots {
            if let Some(published) = root.published {
                roots.push((published, root.ty));
            }
        }
    }
    roots
}

/// The reading of the platform resource published at `published` (`settings/notifications`,
/// `session:people`, `accounts`), as the session hands it to a view.
pub fn set_reading(host: &Host, published: &str, reading: &serde_json::Value) {
    let (published, ty) = reading_roots()
        .into_iter()
        .find(|(path, _)| path == published)
        .unwrap_or_else(|| panic!("{published} is a reading the host publishes"));
    let target = ResourceRef::parse_id(&published, ty).expect("a resource id");
    host.runtime()
        .set_reading(&target, &reading.to_string())
        .expect("the reading is set");
}

/// The reading the session publishes for the file question `question` (`desktop:browse`): the
/// folder it opened in, what it holds, the places beside it, and what went wrong (`notice`, empty
/// for none).
pub fn browse_reading(question: &str, notice: &str) -> serde_json::Value {
    serde_json::json!({
        "question": question,
        "folder": "/home/ada/Notes",
        "root": "/home/ada/Notes",
        "home": "/home/ada",
        "entries": [
            {
                "name": "Drafts",
                "path": "/home/ada/Notes/Drafts",
                "folder": true,
                "size": 0,
                "modified": "2026-11-01T09:00:00Z",
                "hidden": false
            },
            {
                "name": "Plan.md",
                "path": "/home/ada/Notes/Plan.md",
                "folder": false,
                "size": 1200,
                "modified": "2026-11-02T10:00:00Z",
                "hidden": false
            }
        ],
        "places": [
            {
                "name": "media",
                "path": "/media",
                "folder": true,
                "size": 0,
                "modified": "",
                "hidden": false
            }
        ],
        "notice": notice
    })
}

/// What the view drew, kind by kind, for a failing assertion to read.
pub fn drawn(tree: &UiNode) -> String {
    let mut lines = Vec::new();
    drawn_lines(tree, &mut lines);
    lines.join("\n")
}

/// `node` and everything under it, one line each: its kind and the props it carries.
fn drawn_lines(node: &UiNode, lines: &mut Vec<String>) {
    let words: Vec<String> = node
        .props
        .iter()
        .filter_map(|(name, value)| match value {
            Value::Text(text) => Some(format!("{name}={text:?}")),
            Value::Bool(flag) => Some(format!("{name}={flag}")),
            _ => None,
        })
        .collect();
    lines.push(format!("{}{{{}}}", node.kind, words.join(" ")));
    for child in &node.children {
        drawn_lines(child, lines);
    }
}

/// The key of the control of `kind` whose label reads `label`, as a view lays it out.
pub fn labelled(tree: &UiNode, kind: &str, label: &str) -> String {
    tree.of_kind(kind)
        .into_iter()
        .find(|node| node.props.get("label") == Some(&Value::text(label)))
        .unwrap_or_else(|| panic!("a {kind} labelled {label}; the view drew {}", drawn(tree)))
        .key
        .clone()
}

/// The key of the first control of `kind` under a row titled `title`: a setting's control, by
/// the words beside it. Rows may share a title — the person's own rule and one app's are both
/// "Show banners" — so the first row that holds a control of `kind` answers.
pub fn control_under(tree: &UiNode, title: &str, kind: &str) -> String {
    fn find<'a>(node: &'a UiNode, kind: &str) -> Option<&'a UiNode> {
        if node.kind == kind {
            return Some(node);
        }
        node.children.iter().find_map(|child| find(child, kind))
    }
    tree.of_kind("ui.ListRow")
        .into_iter()
        .filter(|row| row.props.get("title") == Some(&Value::text(title)))
        .find_map(|row| find(row, kind))
        .unwrap_or_else(|| {
            panic!(
                "a {kind} under a row titled {title}; the view drew {}",
                drawn(tree)
            )
        })
        .key
        .clone()
}

/// Stage the workspace `host` is in as having `members`: each person among them added through
/// the workspace's add-member action and anyone no longer among them (a person or an agent a
/// scenario named) removed through its remove-member action, as the host's viewer, and every
/// one of them with their role in the policy the host decides by, which decides by `reads` who
/// reads what (`None`: everyone reads everything).
pub fn stage_members(
    host: &Host,
    members: Vec<tilolang_runtime::members::Member>,
    reads: Option<Rc<tilolang_runtime::members::Reads>>,
) {
    for gone in host.runtime().members() {
        if !members.iter().any(|member| member.id == gone.id) {
            host.remove_workspace_member(&gone.who()).unwrap();
        }
    }
    for member in members.iter().filter(|member| member.id.is_person()) {
        host.add_workspace_member(&member.who()).unwrap();
    }
    host.take_member_policy(members, reads);
}

/// Stage the people `policy` names (its owner and its members) in the workspace `host` is in,
/// through the workspace's add-member action: the store here keeps no governance of its own, so
/// its members' resource is a plain record the test writes as the workspace would.
pub fn stage_people(host: &Host, policy: &tilo_action_policy::WorkspacePolicy) {
    for person in policy.owner.iter().chain(policy.members.keys()) {
        host.add_workspace_member(&tilolang_tilo::personal::actor(person))
            .expect("the workspace adds its people");
    }
}

/// What a window sent to other apps, in order: the invocations the shell would carry out.
#[path = "support/invoker.rs"]
pub mod invoker;

pub use invoker::Sent;

/// An app that shows a window over what the device reads, on a host of its own: the platform
/// packages it `use`s loaded, its `window` view found, and what it asks of other apps recorded.
pub struct Pane {
    pub host: Host,
    pub sent: Sent,
    me: Actor,
    root: Option<ResourceRef>,
    view: String,
    actions: Vec<(String, String)>,
    roles: Vec<(String, Option<String>)>,
    views: Vec<(String, String)>,
    types: Vec<(String, String)>,
    /// The app's id and its words in its source language, as its module carries them.
    app: (String, String),
}

impl Pane {
    /// `source` loaded on a host that runs as `me`. Only the packages it `use`s: the whole
    /// platform carries the actions package the host already runs, and a host loads one package
    /// once.
    pub fn install(me: &Actor, source: &str) -> Self {
        Self::install_with_ids(me, source, "")
    }

    /// [`Self::install`] with the ids `ids` (an `app.ids`) keeps: what an app's translations
    /// are keyed by.
    pub fn install_with_ids(me: &Actor, source: &str, ids: &str) -> Self {
        let host = Host::new(me.clone(), || None).expect("a host");
        let metas = tilolang_tilo::platform::named_platform_packages(source)
            .expect("the platform's packages read");
        for meta in &metas {
            host.runtime()
                .load_foreign(meta.clone())
                .expect("the device is loaded");
        }
        let ids = tilolang::IdsLock::parse(ids).expect("the ids parse");
        let compiled = tilolang::compile_package(source, &ids, &metas)
            .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
        let package = host.load_compiled(&compiled).expect("the app loads");
        let app = (
            package.meta.app.clone(),
            tilolang::messages::source_catalogue(&package.meta),
        );
        let views: Vec<(String, String)> = package
            .meta
            .views
            .iter()
            .map(|view| (view.name.clone(), view.id.clone()))
            .collect();
        let types = package
            .meta
            .types
            .iter()
            .map(|ty| (ty.name.clone(), ty.id.clone()))
            .collect();
        let view = views
            .iter()
            .find(|(name, _)| name == "window")
            .map_or_else(String::new, |(_, id)| id.clone());
        let actions = package
            .meta
            .actions
            .iter()
            .map(|action| (action.name.clone(), action.id.clone()))
            .collect();
        let roles = package
            .meta
            .actions
            .iter()
            .map(|action| (action.name.clone(), action.role.clone()))
            .collect();
        let sent = Sent::default();
        host.runtime().set_foreign_invoker(sent.clone());
        Self {
            host,
            sent,
            roles,
            views,
            types,
            me: me.clone(),
            root: None,
            view,
            actions,
            app,
        }
    }

    /// What the system's History says of each version of `at`, oldest first, in `locale`: the
    /// app's own words, with `translation` (a `locales/<language>.ftl`) over its source words,
    /// read by the one reader History says every app's versions with.
    pub fn history(&self, at: &ResourceRef, locale: &str, translation: &str) -> Vec<String> {
        self.history_as(&self.me, at, locale, translation)
    }

    /// [`Self::history`] as `reader` reads it: the values of each change they may see.
    pub fn history_as(
        &self,
        reader: &Actor,
        at: &ResourceRef,
        locale: &str,
        translation: &str,
    ) -> Vec<String> {
        let (app, source) = &self.app;
        let words =
            tilolang_tilo::versions::Catalogue::new(locale, &[translation, source.as_str()]);
        let versions = self
            .host
            .runtime()
            .versions(at)
            .expect("the store reads its versions");
        let mut history = serde_json::json!({
            "versions": versions
                .iter()
                .map(|version| {
                    tilolang_tilo::versions::version_entry(&self.host, app, version, Some(reader))
                })
                .collect::<Vec<_>>(),
        });
        tilolang_tilo::versions::say_versions(&mut history, &[], &words, locale);
        history["versions"]
            .as_array()
            .expect("the versions are listed")
            .iter()
            .map(|version| version["sentence"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// What the app asks of other apps is run by the host's own resources, not carried out
    /// elsewhere: the runtime of a task's host, which holds no records of its own.
    pub fn delegating(self) -> Self {
        self.host.runtime().set_invoker(self.sent.clone());
        self
    }

    /// The device's reading at `resource`, as this JSON.
    pub fn reading(self, resource: &ResourceRef, json: &str) -> Self {
        self.host
            .runtime()
            .set_reading(resource, json)
            .expect("the reading is set");
        self
    }

    /// The window is the view `name` (the app's `window` view when this is not said).
    pub fn viewing(mut self, name: &str) -> Self {
        self.view = self
            .views
            .iter()
            .find(|(view, _)| view == name)
            .map_or_else(|| panic!("the {name} view"), |(_, id)| id.clone());
        self
    }

    /// The app's root, made from its type `name` (an id, or a name the app's own types give).
    pub fn rooted(mut self, name: &str) -> Self {
        let ty = self
            .types
            .iter()
            .find(|(ty, _)| ty == name)
            .map_or(name, |(_, id)| id.as_str());
        self.root = Some(self.host.runtime().create_root(ty).expect("the app's root"));
        self
    }

    /// The app's root, the one its application id names.
    pub fn rooted_of(mut self, app: &str) -> Self {
        self.root = Some(self.host.root_of(app).expect("the app's root"));
        self
    }

    /// The id the action `name` is stored and invoked by.
    pub fn action_id(&self, name: &str) -> &str {
        self.actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map_or_else(|| panic!("no action {name}"), |(_, id)| id.as_str())
    }

    /// How the action `name` presents itself (`destructive`, `primary`, ...), where it says.
    pub fn role(&self, name: &str) -> Option<&str> {
        self.roles
            .iter()
            .find(|(asked, _)| asked == name)
            .and_then(|(_, role)| role.as_deref())
    }

    /// The device's reading at `target` changes to this JSON.
    pub fn device_says(&self, target: &ResourceRef, json: &str) {
        self.host
            .runtime()
            .set_reading(target, json)
            .expect("the reading is set");
    }

    pub fn root(&self) -> &ResourceRef {
        self.root.as_ref().expect("the app has a root")
    }

    pub fn root_value(&self) -> Value {
        Value::resource(self.root())
    }

    /// Run the action `name` as the person, answering what the runtime says when it refuses.
    pub fn try_call(&self, name: &str, args: Vec<Value>) -> Result<Value, String> {
        let id = self
            .actions
            .iter()
            .find(|(asked, _)| asked == name)
            .map(|(_, id)| id.clone())
            .ok_or_else(|| format!("no action {name}"))?;
        match self
            .host
            .runtime()
            .invoke_action(&self.me, (id.as_str(), args))
            .map_err(|why| why.to_string())?
        {
            tilolang_runtime::InvokeOutcome::Done(value) => Ok(value),
            other => Err(format!("{name} answers {other:?}")),
        }
    }

    /// Run the action `name` as the person, which must answer.
    pub fn call(&self, name: &str, args: Vec<Value>) -> Value {
        self.try_call(name, args)
            .unwrap_or_else(|why| panic!("{name} runs: {why}"))
    }

    /// The window, opened over the root.
    pub fn window(&self) -> ViewInstance {
        self.host
            .runtime()
            .open_view(&self.me, &self.view, vec![self.root_value()])
            .expect("the window opens")
    }
}

/// The Settings app as it ships, on a host that runs as Ada with the platform's packages it
/// reads through loaded, as a window's process loads them.
pub fn settings_host() -> (Host, tilolang::Compiled) {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl/settings");
    let source = tilolang::PackageSource::read_dir(&dir).expect("the package reads");
    let ids = tilolang::IdsLock::parse(
        &std::fs::read_to_string(dir.join("app.ids")).expect("the package's ids"),
    )
    .expect("its ids parse");
    let metas = settings_packages().expect("the platform's packages read");
    let compiled =
        tilolang::compile_package_source(&source, &ids, &metas).expect("the package compiles");
    let host = Host::new(
        Actor::from(tilolang_tilo::runtime::ids::MemberId::person("ada")),
        || None,
    )
    .expect("a host");
    host.load_compiled(&compiled).expect("the package loads");
    tilolang_tilo::platform::load(host.runtime(), &compiled.meta.uses);
    (host, compiled)
}

/// A package's Rust crate, built for this machine, as the package's engine: what the runtime's
/// wasm host answers with the module the package carries (`carried.rs` runs that module).
pub struct RustCrate<P>(pub P);

impl<P: tilolang_rust::Package + Send + 'static> tilolang_engine::Provider for RustCrate<P> {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        self.0.call(op, input)
    }

    fn view(&self, name: &str, input: &str) -> Result<String, String> {
        self.0.view(name, input).map(|node| node.to_json())
    }
}

/// The device's engine work as an app's process answers it: from the engines registered with
/// [`tilolang_engine`], where the runtime registers the Rust a package carries.
pub struct Registered;

impl tilolang_runtime::host_work::EngineHost for Registered {
    fn call(&self, app: &str, op: &str, input: &str) -> Result<String, String> {
        tilolang_engine::answer(app, op, input)
    }

    fn start(
        &self,
        _: &str,
        op: &str,
        _: &str,
        _: &tilolang_runtime::host_work::JobHandlers,
    ) -> Result<String, String> {
        Err(format!("`{op}` is no job of this package"))
    }

    fn job(&self, _: &str) -> Result<Option<serde_json::Value>, String> {
        Ok(None)
    }

    fn cancel(&self, _: &str) -> bool {
        false
    }
}

/// Register `package` as the Rust `app` carries, once per test binary.
pub fn carry_rust<P: tilolang_rust::Package + Send + 'static>(app: &str, package: P) {
    static CARRIED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let mut carried = CARRIED.lock().unwrap();
    if !carried.iter().any(|held| held == app) {
        tilolang_engine::register_carried(app, std::sync::Arc::new(RustCrate(package)))
            .expect("the crate registers");
        carried.push(app.to_owned());
    }
}
