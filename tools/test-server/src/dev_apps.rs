//! The tilolang apps a test's device has installed, for the session's tests and the daemon's:
//! each `apps/tl/<name>` built with `tilolang build` into a signed `.tapp` , and installed with
//! `package-store` into the test's own app store, the way `app` installs a person's app
//! and `tilolang run` installs a dev session's.
//! A session reads the apps the way it reads any installed app: the payload from its store row,
//! the manifest the launcher opens it with, and the origins the connector planning plans from.
//! Nothing here compiles a package into a session; the only thing a test seeds is each app's first
//! scenario, which the session's `seeded_apps` does.
//! The packages are copied to a scratch directory before they are built: a build writes each
//! package's ids lock and source catalogue, and a test never writes the tree it runs from.
//! The build of the apps a test asks for is made once for the test processes of a run, and read
//! again by a later run that would build the same ([`built_dirs`]): a run starts a process per
//! test, and each built the same packages again before its first line. Every process still
//! installs the packages into a store of its own.

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    clippy::too_many_lines,
    reason = "test support: a package that does not build is the test's failure, and one builder describes a whole runtime bundle"
)]

use std::fmt::Write as _;
use std::hash::{Hash as _, Hasher as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime};

use tilo_app_builder::tilolang_package::{self as package, BuildOptions};
use tilo_app_package::pack::SigningIdentity;

/// The tilolang packages a development session installs, by the directory under `apps/tl` : the
/// package ids the session's `seeded_apps::APPS` names are these, and the shell is the first:
/// the session loads `so.tilo.shell` from the store as it loads any app, and this build's copy
/// stands in only where the store holds none (docs/designs/app-language/shell.md §6). Discussion
/// is no app of the session's: Tasks and Notes are made with it, and it is installed as no app
/// of its own, so their comments stay in their own records.
pub const APPS: [&str; 9] = [
    "shell",
    "notes",
    "tasks",
    "chat",
    "mail",
    "tube",
    "passwords",
    "files",
    "scratchpad",
];

/// The apps a test installs into a session of its own, beside [`APPS`]: no development session
/// starts them, and a session a test gave one opens it as a person's device opens an app it
/// installed.
pub const EXTRA: [&str; 4] = ["shortcuts", "gallery", "clocks", "slides"];

/// The tree's `apps/tl` .
fn packages() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../apps/tl")
}

/// The Tilo runtime the packages a test builds name: the release the tree's apps declare
/// (`tilo-runtime/2026.07`). Nothing here launches an app in a sandbox — a test's session reads the
/// packages and plans their connectors — so the bundle need not be installed on the machine the
/// test runs on, and a build on a builder without one is the same test.
fn runtime() -> &'static str {
    package::DEFAULT_TILO_RUNTIME
}

/// The publisher key file of a build, in the build's own directory.
const PUBLISHER: &str = "publisher.json";

/// The list a finished build ends with, in the build's own directory: a line for each app, the
/// directory of `apps/tl` it was built from, its package id, its `.tapp`, and the manifest the
/// build staged beside them, from the build's output. A build that has it is whole.
const BUILT: &str = "apps";

/// How long a build is kept once another takes its place: a build is made anew whenever the apps
/// it makes or this program change, so the ones before it are of no use to anyone. No run lasts
/// as long, so none is removed under a process that reads it.
const KEPT: Duration = Duration::from_secs(24 * 60 * 60);

/// The publisher key every package of the run is built and signed with: the test run's own, kept
/// in a directory named for the program that signs with it, so every build of the run is signed
/// by one publisher whatever packages it makes. The key file is the one
/// [`tilo_app_builder::tilolang_package::identity_at`] writes; each build reads it again, since `SigningIdentity` is
/// not `Clone`.
fn publisher() -> SigningIdentity {
    tilo_app_builder::tilolang_package::identity_at(&publisher_dir().join(PUBLISHER))
        .expect("a publisher key")
}

/// Where the run's publisher key stands: the program that signs with it is the run, so a build
/// made by the same program reads the same key however many packages it makes.
fn publisher_dir() -> PathBuf {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    let program = std::env::current_exe().expect("this test's program");
    let compiled = std::fs::metadata(&program).expect("this test's program reads");
    program.hash(&mut hasher);
    compiled.len().hash(&mut hasher);
    compiled.modified().ok().hash(&mut hasher);
    builds().join(format!("publisher-{:016x}", hasher.finish()))
}

/// One built package of a build: its package id, its signed `.tapp` and the manifest the build
/// staged beside it (what names the runtimes the app runs on).
#[derive(Clone, Debug)]
pub(crate) struct BuiltApp {
    pub(crate) app: String,
    pub(crate) tapp: PathBuf,
    pub(crate) manifest: PathBuf,
}

/// One build of a set of apps: where it stands, and each app's package id with its signed
/// `.tapp`, in the order they were built.
struct Built {
    apps: Vec<BuiltApp>,
}

/// The directories under `apps/tl` that build the packages `ids` name: what a test installs
/// names an app by its package id (`so.tilo.file-explorer` is `apps/tl/files`).
fn app_dirs(ids: &[&str]) -> Vec<String> {
    static DIRS: OnceLock<std::collections::HashMap<String, String>> = OnceLock::new();
    let known = DIRS.get_or_init(|| {
        let mut known = std::collections::HashMap::new();
        for entry in std::fs::read_dir(packages())
            .expect("the packages read")
            .filter_map(Result::ok)
        {
            let dir = entry.path();
            if !dir.is_dir() {
                continue;
            }
            let Some(name) = dir.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if let Some(id) = declared_id(&dir) {
                known.insert(id, name.to_owned());
            }
        }
        known
    });
    ids.iter()
        .map(|id| {
            known
                .get(*id)
                .unwrap_or_else(|| panic!("apps/tl builds no app {id}"))
                .clone()
        })
        .collect()
}

/// The package id an app directory declares: its `app <id> "Name"` line.
fn declared_id(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join("app.tl")).ok()?;
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("app ")?.trim_start();
        let (id, after) = rest.split_once(char::is_whitespace)?;
        after.contains('"').then(|| id.to_owned())
    })
}

/// The apps `apps` (directories under `apps/tl`) built from this tree into signed `.tapp`s, once
/// for every test process of a run that would build the same: the build stands in a directory
/// named for the set and what its apps are made from ([`revision`]), under the build tree's own
/// temporary directory, which the processes of a run share. A process that finds it whole reads
/// it. One that does not builds the apps where a test's own files go, copies what it built beside
/// the others and moves the copy into place, so a build is only ever seen whole, and two processes
/// that build at once both end with a whole one. Two sets of apps are two directories, so
/// processes that install different apps never write over each other.
///
/// # Panics
/// A package does not compile, or a file cannot be written.
fn built_dirs(apps: &[&str]) -> Arc<Built> {
    static BUILDS: OnceLock<Mutex<std::collections::HashMap<String, Arc<Built>>>> = OnceLock::new();
    let mut requested = apps.to_vec();
    requested.sort_unstable();
    requested.dedup();
    let key = revision(&requested);
    let cache = BUILDS.get_or_init(Default::default);
    if let Some(held) = cache
        .lock()
        .expect("the builds this process made")
        .get(&key)
    {
        return Arc::clone(held);
    }
    let builds = builds();
    let dir = builds.join(&key);
    if !dir.join(BUILT).is_file() {
        let _lock = lock_build(&builds.join(format!(".lock-apps-{key}")));
        if !dir.join(BUILT).is_file() {
            forget_old(&builds, &dir);
            // The build writes a few hundred small files, and the build tree's disk is slower
            // than the test's own temporary directory: only the packages are kept there.
            let scratch = tempfile::tempdir().expect("a directory to build the apps in");
            build_into(scratch.path(), &requested);
            let staging = tempfile::Builder::new()
                .prefix(".building-")
                .tempdir_in(&builds)
                .expect("a directory beside the builds");
            copy_tree(scratch.path(), staging.path());
            let staged = staging.keep();
            // Another process may have finished the same build first: either is whole, so the one
            // that stands is the one read.
            if std::fs::rename(&staged, &dir).is_err() {
                std::fs::remove_dir_all(&staged).ok();
            }
        }
    }
    let list = std::fs::read_to_string(dir.join(BUILT))
        .unwrap_or_else(|error| panic!("the build at {} is whole: {error}", dir.display()));
    let apps = list
        .lines()
        .map(|line| {
            let mut parts = line.splitn(4, '\t');
            let (Some(_from), Some(app), Some(tapp), Some(manifest)) =
                (parts.next(), parts.next(), parts.next(), parts.next())
            else {
                panic!(
                    "a built app names its directory, its id, its package and its manifest: {line}"
                );
            };
            BuiltApp {
                app: app.to_owned(),
                tapp: dir.join("tapps").join(tapp),
                manifest: dir.join("tapps").join(manifest),
            }
        })
        .collect();
    let held = Arc::new(Built { apps });
    cache
        .lock()
        .expect("the builds this process made")
        .entry(key)
        .or_insert_with(|| Arc::clone(&held));
    held
}

/// [`built_dirs`] for the apps `ids` name by their package ids.
fn built(ids: &[&str]) -> Arc<Built> {
    let dirs = app_dirs(ids);
    let dirs: Vec<&str> = dirs.iter().map(String::as_str).collect();
    built_dirs(&dirs)
}

/// Where the builds stand: the build tree's temporary directory, which outlives each test process
/// of a run, shared by all of them. Where it cannot be written (a run that moved its test binaries
/// to a machine without the build tree) it is the process's own temporary directory, and the
/// process builds for itself.
fn builds() -> PathBuf {
    let shared = target_tmp().join("tilo-test-apps");
    if std::fs::create_dir_all(&shared).is_ok() {
        return shared;
    }
    let own = std::env::temp_dir().join("tilo-test-apps");
    std::fs::create_dir_all(&own).expect("a directory for the apps' build");
    own
}

/// The build tree's temporary directory: what Cargo gives an integration test as
/// `CARGO_TARGET_TMPDIR`, as a library cannot read it at build time (the variable exists only for
/// the test targets). `CARGO_TARGET_DIR` names it in a run that sets it; otherwise the test
/// binary's own target directory (`<target>/debug/deps/<test>`) is three directories above it.
fn target_tmp() -> PathBuf {
    if let Some(dir) = std::env::var_os("CARGO_TARGET_TMPDIR") {
        return PathBuf::from(dir);
    }
    if let Some(dir) = std::env::var_os("CARGO_TARGET_DIR") {
        return PathBuf::from(dir).join("tmp");
    }
    std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()?
                .parent()?
                .parent()
                .map(|target| target.join("tmp"))
        })
        .unwrap_or_else(std::env::temp_dir)
}

/// What a build of `apps` is made from, as one word: the set, every file of the packages each app
/// reads, by its path and what it holds, and the program that compiles them, which is this test
/// binary. Two processes answer the same word only where they would build the same apps from the
/// same sources with the same compiler, however many runs apart they are.
fn revision(apps: &[&str]) -> String {
    fn files_below(dir: &Path, files: &mut Vec<PathBuf>) {
        for entry in std::fs::read_dir(dir).expect("the packages read") {
            let path = entry.expect("the packages' entries read").path();
            if path.is_dir() {
                files_below(&path, files);
            } else {
                files.push(path);
            }
        }
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // The layout the build writes, so a directory an earlier one left is never read as this
    // one's: a list of `.tapp`s that names no manifest beside them is not this build.
    "apps-v1".hash(&mut hasher);
    // The code that compiles and packs them: a test program whose size and time a cached build
    // of it happens to repeat must not read a build an older packer made (one that left the
    // modules of the apps a package uses out of its `.tapp`).
    let tree = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut packer = Vec::new();
    for dir in [
        "crates/lang/tilolang-cli/src",
        "crates/core/tilo-app-package/src",
    ] {
        files_below(&tree.join(dir), &mut packer);
    }
    packer.sort();
    for file in packer {
        std::fs::read(&file)
            .expect("the packer's source reads")
            .hash(&mut hasher);
    }
    let program = std::env::current_exe().expect("this test's program");
    let compiled = std::fs::metadata(&program).expect("this test's program reads");
    program.hash(&mut hasher);
    compiled.len().hash(&mut hasher);
    compiled.modified().ok().hash(&mut hasher);
    let packages = packages();
    for app in apps {
        app.hash(&mut hasher);
    }
    // What each app is made of: the package and the packages it uses, as the build resolves them
    // (the same resolution it copies to its scratch directory).
    let mut files = Vec::new();
    for app in apps {
        let dirs = tilo_app_builder::tilolang_package::package_dirs(
            &packages.join(app),
            std::slice::from_ref(&packages),
        )
        .unwrap_or_else(|error| panic!("{app}'s packages resolve: {error}"));
        for dir in dirs {
            files_below(&dir, &mut files);
        }
    }
    files.sort();
    files.dedup();
    for file in files {
        file.strip_prefix(&packages)
            .unwrap_or(&file)
            .hash(&mut hasher);
        std::fs::read(&file)
            .expect("a package's file reads")
            .hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}

/// Hold an exclusive advisory lock on `path` while building a shared test artifact, so parallel
/// test processes build it once instead of multiplying peak disk and CPU by test concurrency.
fn lock_build(path: &Path) -> advisory_lock::FileLock {
    let file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path)
        .unwrap_or_else(|error| panic!("build lock {} opens: {error}", path.display()));
    advisory_lock::FileLock::exclusive(file)
        .unwrap_or_else(|error| panic!("build lock {} locks: {error}", path.display()))
}

/// Remove the builds under `builds` made longer ago than [`KEPT`], the one at `dir` excepted:
/// those of packages and programs since changed, and what a build that was killed left half made.
fn forget_old(builds: &Path, dir: &Path) {
    let Ok(entries) = std::fs::read_dir(builds) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let old = entry
            .metadata()
            .and_then(|held| held.modified())
            .ok()
            .and_then(|made| SystemTime::now().duration_since(made).ok())
            .is_some_and(|age| age > KEPT);
        if old && path != dir {
            std::fs::remove_dir_all(&path).ok();
        }
    }
}

/// Build `apps` (directories under `apps/tl`) from this tree into signed `.tapp`s under `dir` ,
/// signed with the run's publisher key ([`publisher`]), and end with the list of what was built
/// ([`BUILT`]).
///
/// # Panics
/// A package does not compile, or a file cannot be written.
fn build_into(dir: &Path, apps: &[&str]) {
    let source = dir.join("tl");
    let out = dir.join("tapps");
    // A device with no apps still needs a complete build, including the package directory.
    std::fs::create_dir(&out).expect("the package output directory");
    let publisher = publisher();
    let mut made: Vec<(&str, String, String, String)> = Vec::new();
    for app in apps {
        // A build writes the package's ids lock and source catalogue, so the tree's own copy is
        // never built: a scratch copy of the package and of the packages it uses.
        let dirs =
            tilo_app_builder::tilolang_package::package_dirs(&packages().join(app), &[packages()])
                .unwrap_or_else(|error| panic!("{app}'s packages resolve: {error}"));
        for dir in &dirs {
            let name = dir.file_name().expect("a package directory is named");
            let target = source.join(name);
            if !target.is_dir() {
                copy_tree(dir, &target);
            }
        }
        let built = package::build(
            &BuildOptions {
                dir: source.join(app),
                // The packages it uses are the copied tilolang ones, and the native apps whose
                // surfaces they read (`use so.tilo.session`, `apps/tl/session`'s).
                search: vec![source.clone(), packages()],
                out: out.clone(),
                tilo_runtime: runtime().to_owned(),
                tilolang_runtime: package::default_tilolang_runtime(),
                version: "0.1.0".to_owned(),
                locked: false,
            },
            &publisher,
        )
        .unwrap_or_else(|error| panic!("{app} builds: {error}"));
        // The build answers the packages the app is made with first, and the app itself last:
        // the app is what is installed, as a person installs an app and not the packages it is
        // made with (Discussion among them, whose records Tasks and Notes keep in their own).
        let named = built
            .into_iter()
            .last()
            .unwrap_or_else(|| panic!("{app} builds no package"));
        if !made.iter().any(|(_, built, _, _)| *built == named.app) {
            let tapp = named
                .tapp
                .file_name()
                .expect("a built .tapp is named")
                .to_string_lossy()
                .into_owned();
            // The manifest stands in a directory of its own beside the `.tapp`s, so the list keeps
            // its path from the build's output, where [`built_dirs`] reads it back.
            let manifest = named
                .manifest
                .strip_prefix(&out)
                .expect("a built manifest is under the build's output")
                .to_string_lossy()
                .into_owned();
            made.push((app, named.app, tapp, manifest));
        }
    }
    // What a build leaves beside its `.tapp`s is of no use once they are packed: the copied
    // sources and each package's staged payload. Each package's manifest stays where the build put
    // it: a device that installs the build reads it to bring the runtimes its app names.
    std::fs::remove_dir_all(&source).ok();
    for staged in std::fs::read_dir(&out)
        .expect("the built packages read")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
    {
        std::fs::remove_dir_all(staged.join("payload")).ok();
    }
    let mut list = String::new();
    for (from, app, tapp, manifest) in &made {
        list.push_str(from);
        list.push('\t');
        list.push_str(app);
        list.push('\t');
        list.push_str(tapp);
        list.push('\t');
        list.push_str(manifest);
        list.push('\n');
    }
    std::fs::write(dir.join(BUILT), list).expect("the list of what was built");
}

/// Install [`APPS`], built from this tree into signed `.tapp`s ([`built`]), into the app store
/// under `store`: what a device's app store holds once a person installed them. The second
/// argument is where a process once made a build of its own; the build is the run's now, and its
/// callers still name one.
///
/// # Panics
/// A package does not compile, the store refuses one, or a file cannot be written.
pub fn install(store: &Path, _scratch: &Path) -> Vec<String> {
    let built = built_dirs(&APPS);
    let mut installed = Vec::new();
    for package in &built.apps {
        install_tapp(&package.tapp, store);
        installed.push(package.app.clone());
    }
    installed
}

/// The apps the directories `apps` name (under `apps/tl`) build to, from the run's build:
/// their package ids, signed `.tapp`s and staged manifests. A device's installer uses it to
/// install the apps a test's daemon starts, without building them again.
///
/// # Panics
/// A package does not compile, or the build cannot be read.
pub(crate) fn built_for(apps: &[&str]) -> Vec<BuiltApp> {
    built_dirs(apps).apps.clone()
}

/// The signed package of `app`, by its package id, as this run built it ([`built`]): what a
/// workspace's install hands over.
///
/// # Panics
/// The run built no such app, or its package does not read.
pub fn package(app: &str) -> Vec<u8> {
    let built = built(&[app]);
    let package = built
        .apps
        .iter()
        .find(|package| package.app == app)
        .unwrap_or_else(|| panic!("this run built no {app}"));
    std::fs::read(&package.tapp).expect("the built .tapp reads")
}

/// List the run's publisher ([`publisher`]) as the publisher of the apps the system ships, in the
/// system store `store`: what the image build writes beside the apps it ships. Settings, which
/// asks to change every setting, holds that capability only when its publisher is listed there, so
/// a store a test fills with the run's build ships its Settings as an image's does.
///
/// # Panics
/// The list cannot be written.
pub fn list_as_the_systems_publisher(store: &Path) {
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::create_dir_all(store).expect("the system store's directory");
    let list = store.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE);
    let key = hex::encode(publisher().public_key_bytes());
    std::fs::write(&list, format!("{key}\n")).expect("the system's app publishers");
    std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o644))
        .expect("the system's app publishers are the store's own");
}

/// Install the apps `apps` names, by package id, from the run's build ([`built`]): what a
/// session's tests install when they open some of the apps and not all. The packages they were
/// built with (Tasks names Contacts) are installed first, as a store installs nothing whose
/// imports it does not hold. Answers the named apps' ids.
///
/// # Panics
/// The run built no app of a name, the store refuses one, or a file cannot be written.
pub fn install_named(store: &Path, apps: &[&str]) -> Vec<String> {
    let built = built(apps);
    for package in built
        .apps
        .iter()
        .filter(|package| !apps.contains(&package.app.as_str()))
    {
        install_tapp(&package.tapp, store);
    }
    let mut installed: Vec<String> = Vec::new();
    for name in apps {
        let package = built
            .apps
            .iter()
            .find(|package| package.app == *name)
            .unwrap_or_else(|| {
                let ids: Vec<&str> = built.apps.iter().map(|app| app.app.as_str()).collect();
                panic!("this run built no app {name}; it built {ids:?}")
            });
        let began = std::time::Instant::now();
        install_tapp(&package.tapp, store);
        println!(
            "{}: installed in {:.1} ms",
            package.app,
            began.elapsed().as_secs_f64() * 1000.0
        );
        installed.push(package.app.clone());
    }
    installed
}

/// Install the apps `apps` names into the store the device of `home` reads, with the runtimes
/// they run on: what a person's computer holds once they installed the apps, before its daemon
/// starts. A daemon reads its store once, as it starts, so a test that launches one of these apps
/// installs it before its daemon is started.
///
/// # Panics
/// The run built no app of a name, the store refuses one, or a file cannot be written.
pub fn install_into_device_store(home: &tilo_test_env::TestHome, apps: &[&str]) {
    furnish_store(&home.data().join("tilo-apps"), apps);
}

/// [`install_into_device_store`] at a store a test names itself, such as the one its device's
/// process reads ([`tilo_paths::device_data_dir`]): the apps `apps` names and the runtimes they
/// run on, installed before the daemon that reads them starts.
///
/// # Panics
/// The run built no app of a name, the store refuses one, or a file cannot be written.
pub fn furnish_store(store: &Path, apps: &[&str]) {
    let installed = install_named(store, apps);
    let ids: Vec<&str> = installed.iter().map(String::as_str).collect();
    assert_eq!(ids, apps, "the device's store holds the apps it starts");
    install_runtimes(&store.join("runtimes"));
}

/// Build the tilolang package written at `dir` (a directory of `.tl` files) and install it into
/// the store `store`, signing it with the test process's publisher key. A shell-style package in
/// a test is written into a scratch directory and installed here, exactly as a person installs
/// one into their own store (`shell.md` §6); the session then lists its style like any other.
///
/// # Panics
/// The package does not compile, or the store refuses it.
pub fn install_package(dir: &Path, store: &Path) -> String {
    let out = dir
        .with_file_name(format!(
            "{}-built",
            dir.file_name()
                .expect("a directory is named")
                .to_string_lossy()
        ))
        .join("tapps");
    let built = build_package(dir, &out);
    for (_, tapp) in &built {
        install_tapp(tapp, store);
    }
    std::fs::remove_dir_all(&out).ok();
    built
        .into_iter()
        .last()
        .map(|(app, _)| app)
        .unwrap_or_default()
}

/// Build the tilolang package written at `dir` into `out`, signed with the test process's
/// publisher key: each app it makes, and the `.tapp` it is in.
fn build_package(dir: &Path, out: &Path) -> Vec<(String, PathBuf)> {
    std::fs::create_dir_all(out).expect("a scratch directory for the build");
    package::build(
        &BuildOptions {
            dir: dir.to_path_buf(),
            search: vec![packages()],
            out: out.to_path_buf(),
            tilo_runtime: runtime().to_owned(),
            tilolang_runtime: package::default_tilolang_runtime(),
            version: "0.1.0".to_owned(),
            locked: false,
        },
        &publisher(),
    )
    .unwrap_or_else(|error| panic!("{} builds: {error}", dir.display()))
    .into_iter()
    .map(|app| (app.app, app.tapp))
    .collect()
}

/// Install the package `tapp` into the store `store`, as a person installs one they downloaded.
pub(crate) fn install_tapp(tapp: &Path, store: &Path) {
    // Share the run's AOT-compiled module cache across test processes whenever installing into a
    // device's `<data>/tilo-apps` store: otherwise each test's isolated `TempDir` cold-compiles
    // `so.tilo.shell` and the seeded apps through Cranelift from scratch (~8-30s per test).
    if store.file_name().is_some_and(|name| name == "tilo-apps")
        && let Some(data) = store.parent()
    {
        share_compiled(data);
    }
    let source = tapp.display().to_string();
    package_store::PackageStore::at(store)
        .install(
            std::io::BufReader::new(std::fs::File::open(tapp).expect("the built .tapp reads")),
            move |_meta| {
                Ok(package_store::Admission {
                    pinned: false,
                    attested_by: String::new(),
                    source,
                    held: false,
                })
            },
            None,
        )
        .unwrap_or_else(|error| panic!("{}: {error}", tapp.display()));
}

/// Install the tree's tilolang app `apps/tl/<app>` into the store `store`: an app a development
/// session does not install, which a test installs as a person installs it. It is built once for
/// the test process, from a copy (a build writes the package's ids lock and source catalogue),
/// and every device installs that one package: a release names its package by its hash, so two
/// devices of a workspace run one app only when they hold the same build of it. Answers the
/// package id it installed.
///
/// # Panics
/// The package does not compile, or the store refuses it.
pub fn install_tree_app(app: &str, store: &Path) -> String {
    install_built_once(&packages().join(app), store)
}

/// Install the tree's tilolang app `apps/tl/<app>` into the store `store` built on a tilolang
/// runtime of another version than the run's, with that runtime's bundle beside the run's own
/// runtimes (the run's `tilolang-process`, sealed under the other version): a build of
/// the app that only a process of other runtimes runs, as an update that moves to a new runtime
/// is. Answers the package id it installed and the runtime it names.
///
/// # Panics
/// The package does not compile, the store refuses it, or the runtime cannot be bundled.
pub fn install_tree_app_on_another_runtime(app: &str, store: &Path) -> (String, String) {
    static BAKED: OnceLock<()> = OnceLock::new();
    let scratch = tempfile::tempdir().expect("a directory for the build");
    let copy = scratch.path().join(app);
    copy_tree(&packages().join(app), &copy);
    // The run's runtime under a version of its own: `tilolang/<version>+tilolang.<std>` with the
    // version moved on, so the library the app compiles against is the same one.
    let other = package::default_tilolang_runtime().replacen('+', "-next+", 1);
    let version = other
        .split_once('/')
        .map(|(_, version)| version.to_owned())
        .expect("the tilolang runtime names its version");
    let out = scratch.path().join("built");
    std::fs::create_dir_all(&out).expect("a scratch directory for the build");
    let built = package::build(
        &BuildOptions {
            dir: copy,
            search: vec![packages()],
            out,
            tilo_runtime: runtime().to_owned(),
            tilolang_runtime: other.clone(),
            version: "0.1.0".to_owned(),
            locked: false,
        },
        &publisher(),
    )
    .unwrap_or_else(|error| panic!("{app} builds on {other}: {error}"));
    // Beside the run's runtimes, where its devices' launches look for theirs, and made once for
    // the test process.
    BAKED.get_or_init(|| {
        let bundle = runtimes().bundles.join(&version);
        if bundle.exists() {
            return;
        }
        let std =
            package::write_std(scratch.path()).expect("the standard library the runtime carries");
        runtime_bundle::build_binaries_bundle(
            &bundle,
            &version,
            None,
            Some(&runtimes().publisher),
            &[tilo_test_env::sibling_binary(
                "tilolang-process",
                "tilolang-process",
            )],
            std::slice::from_ref(&std),
        )
        .expect("the other tilolang runtime");
    });
    let mut id = String::new();
    for (installed, tapp) in built.into_iter().map(|app| (app.app, app.tapp)) {
        install_tapp(&tapp, store);
        id = installed;
    }
    (id, other)
}

/// Install the example package `examples/apps/<example>` into the store `store`, as
/// [`install_tree_app`] installs one of the tree's apps.
///
/// # Panics
/// The package does not compile, or the store refuses it.
pub fn install_example_app(example: &str, store: &Path) -> String {
    install_built_once(&packages().join("../../examples/apps").join(example), store)
}

/// [`install_tree_app`] for the package in `source`.
fn install_built_once(source: &Path, store: &Path) -> String {
    static BUILT: OnceLock<
        std::sync::Mutex<std::collections::HashMap<PathBuf, (String, PathBuf)>>,
    > = OnceLock::new();
    static SCRATCH: OnceLock<tempfile::TempDir> = OnceLock::new();
    let mut built = BUILT
        .get_or_init(Default::default)
        .lock()
        .expect("the tree apps this process built");
    // Each build has a directory of its own: an example and an app may share a name.
    let count = built.len();
    let (id, tapp) = built
        .entry(source.to_path_buf())
        .or_insert_with(|| {
            let scratch = SCRATCH
                .get_or_init(|| tempfile::tempdir().expect("a directory for the tree apps' builds"))
                .path()
                .join(count.to_string());
            let name = source
                .file_name()
                .expect("a package's directory has a name");
            let copy = scratch.join(name);
            copy_tree(source, &copy);
            build_package(&copy, &scratch.join("built"))
                .pop()
                .unwrap_or_else(|| panic!("{} builds no app", source.display()))
        })
        .clone();
    drop(built);
    install_tapp(&tapp, store);
    id
}

/// Copy the directory at `from` , a package or a build of them, into `to` , created.
fn copy_tree(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).expect("the copy's directory");
    for entry in std::fs::read_dir(from).expect("the directory reads") {
        let entry = entry.expect("the directory's entries read");
        let target = to.join(entry.file_name());
        if entry.file_type().expect("an entry's kind").is_dir() {
            copy_tree(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).expect("the copied file");
        }
    }
}

/// Make the device's compiled-module cache under `data` the run's one cache, so every test's
/// device reads the machine code the first one compiled rather than compiling it again: the
/// entries are named by the module's digest and the compiler's, so a device reads an entry made
/// for another device of the run and compiles only what none has. Answers whether it is shared.
///
/// # Panics
/// The cache cannot be shared beside the device's data.
pub(crate) fn share_compiled(data: &Path) -> bool {
    let shared = target_tmp().join("tilo-test-compiled");
    if std::fs::create_dir_all(&shared).is_err() || std::fs::create_dir_all(data).is_err() {
        return false;
    }
    let at = data.join(tilo_runtime::device::COMPILED_DIR);
    if at.exists() {
        return true;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&shared, &at).is_ok()
    }
    #[cfg(not(unix))]
    {
        let _ = (&shared, &at);
        false
    }
}

/// The runtimes the tilolang apps of a build run on, as a person's device holds them: the
/// tilolang runtime, whose host (`tilolang-process`) runs an app's code, and the Tilo runtime that
/// host runs on, each a signed bundle in a directory named for its version under [`Self::bundles`].
/// A device takes them into its own store of runtimes ([`install_runtimes`]).
pub struct Runtimes {
    /// The directory the bundles stand in, each in one named for its version.
    pub bundles: PathBuf,
    /// The list of publishers a device's launcher trusts, as a developer's machine names its own
    /// (`TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE`): the key the bundles are signed with.
    pub trusted: PathBuf,
    /// The publisher key the bundles are signed with, as [`tilo_app_package::SigningIdentity`]
    /// reads it: what a further runtime an app names is signed by.
    pub publisher: PathBuf,
    /// The libraries the Tilo runtime bundle carries, as the loader resolves them here: what a
    /// further runtime an app names is bundled from.
    pub libs: Vec<PathBuf>,
}

/// The launcher, and the runtimes and publishers the apps it starts run on, named to this test
/// process the first time it is asked: a device's daemon starts the person's shell, their apps'
/// actions and their own programs as tilolang processes, and finds all three in the variables a
/// developer build honours (`TILO_LAUNCHER_BIN`, [`runtime_bundle::RUNTIME_DIR_ENV`],
/// [`launcher::dev_env::TRUSTED_PUBLISHERS_FILE_ENV`]). Pinned for the process, so every device a
/// test starts afterwards has what the run built.
///
/// `None` when the run built no launcher or host: a device then starts no tilolang process.
pub fn furnished() -> Option<&'static Path> {
    static FURNISHED: OnceLock<Option<PathBuf>> = OnceLock::new();
    FURNISHED
        .get_or_init(|| {
            let launcher = tilo_test_env::binary_if_built("launcher", "tilo-launcher")?;
            tilo_test_env::binary_if_built("tilolang-process", "tilolang-process")?;
            let runtimes = runtimes();
            tilo_test_env::pin("TILO_LAUNCHER_BIN", &launcher);
            tilo_test_env::pin(runtime_bundle::RUNTIME_DIR_ENV, &runtimes.bundles);
            tilo_test_env::pin(
                launcher::dev_env::TRUSTED_PUBLISHERS_FILE_ENV,
                &runtimes.trusted,
            );
            Some(launcher)
        })
        .as_deref()
}

/// [`Runtimes`] made once for a run, from the `tilolang-process` this run built (with
/// `app-launch`, so it draws an app's windows as well as hosting its code) and the libraries it
/// loads: the Tilo runtime is the loader and libraries the host needs, as the image's runtime
/// carries them, and the tilolang runtime is the host alone, as `tilolang dev` bakes it.
///
/// They stand under the build tree's temporary directory, named for what they are made from
/// ([`runtimes_revision`]), as the apps' build is ([`built`]): the first test process of a run
/// builds them, and every later one reads them, so a process pays for the two bundles' copies
/// only when no process of its run has made them yet.
///
/// # Panics
/// The host was not built by the run, a library it loads cannot be found, or a bundle cannot be
/// written.
pub fn runtimes() -> &'static Runtimes {
    static RUNTIMES: OnceLock<Runtimes> = OnceLock::new();
    RUNTIMES.get_or_init(|| {
        let builds = builds();
        let rev = runtimes_revision();
        let root = builds.join(format!("runtimes-{rev}"));
        if !root.join(RUNTIMES_WHOLE).is_file() {
            let _lock = lock_build(&builds.join(format!(".lock-runtimes-{rev}")));
            if !root.join(RUNTIMES_WHOLE).is_file() {
                forget_old(&builds, &root);
                let staging = tempfile::Builder::new()
                    .prefix(".building-runtimes-")
                    .tempdir_in(&builds)
                    .expect("a directory beside the runtimes");
                build_runtimes(staging.path());
                let staged = staging.keep();
                // Another process may have finished the same runtimes first: either is whole, so the
                // one that stands is the one read.
                if std::fs::rename(&staged, &root).is_err() {
                    std::fs::remove_dir_all(&staged).ok();
                }
            }
        }
        Runtimes {
            bundles: root.join("bundles"),
            trusted: root.join("trusted-publishers.txt"),
            publisher: root.join(PUBLISHER),
            libs: std::fs::read_to_string(root.join(LIBRARIES))
                .expect("the completed runtime lists its libraries")
                .lines()
                .filter(|line| !line.is_empty())
                .map(|path| root.join(path))
                .collect(),
        }
    })
}

/// The file a runtimes directory a run built ends with: one that has it is whole.
const RUNTIMES_WHOLE: &str = "runtimes";

/// The list of libraries the Tilo runtime carries, one path a line: read by a process that finds
/// the run's runtimes already built, so a further runtime is bundled from the same libraries.
const LIBRARIES: &str = "libraries";

/// What a runtimes directory is made from: the programs the run built, by their paths and what
/// they hold, the pinned fonts the Tilo runtime carries, and the runtime versions the apps name.
/// A run's shards and the runs after it read the same bundles while these hold, so a 241 MiB
/// bundle is copied and signed once rather than once per shard.
fn runtimes_revision() -> String {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // What this builder writes, so a cache an earlier one made is never read as this one's.
    "runtimes-v2".hash(&mut hasher);
    for (name, binary) in [
        ("tilolang-process", "tilolang-process"),
        ("launcher", "tilo-launcher"),
    ] {
        let program = tilo_test_env::sibling_binary(name, binary);
        let built = std::fs::metadata(&program).expect("a program the run built reads");
        program.hash(&mut hasher);
        built.len().hash(&mut hasher);
        built.modified().ok().hash(&mut hasher);
    }
    #[cfg(unix)]
    if let Some(catalog) = tilo_ui_base::font_catalog::catalog_root() {
        catalog.hash(&mut hasher);
        std::fs::metadata(&catalog)
            .and_then(|held| held.modified())
            .ok()
            .hash(&mut hasher);
    }
    package::default_tilolang_runtime().hash(&mut hasher);
    package::DEFAULT_TILO_RUNTIME.hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Build the two runtimes under `root` and end with [`RUNTIMES_WHOLE`] written: a directory that
/// has it is whole.
fn build_runtimes(root: &Path) {
    {
        use tilo_test_env::SpawnUnderEnvLock as _;
        let bundles = root.join("bundles");
        let identity = runtime_bundle::Identity::generate();
        let key = root.join(PUBLISHER);
        std::fs::write(&key, identity.to_json_bytes()).expect("the runtimes' publisher key");
        let trusted = root.join("trusted-publishers.txt");
        std::fs::write(&trusted, format!("{}\n", identity.public_key_hex()))
            .expect("the publishers a device trusts");
        // The runtime's programs: the host that runs an app's code for its workspace and, started
        // by the launcher for an app's launch, draws the app's windows; and the launcher itself,
        // which a device's daemon starts to run them.
        let programs = [
            tilo_test_env::sibling_binary("tilolang-process", "tilolang-process"),
            tilo_test_env::sibling_binary("launcher", "tilo-launcher"),
        ];
        let version = |runtime: &'static str| {
            runtime.split_once('/').map_or_else(
                || panic!("{runtime} names its version"),
                |(_, version)| version,
            )
        };
        // It carries the standard library the apps are built against, which none of them does.
        let tilolang = package::default_tilolang_runtime();
        let (_, tilolang) = tilolang
            .split_once('/')
            .expect("the tilolang runtime names its version");
        let std = package::write_std(root).expect("the standard library the runtime carries");
        runtime_bundle::build_binaries_bundle(
            &bundles.join(tilolang),
            tilolang,
            None,
            Some(&key),
            &programs[..1],
            std::slice::from_ref(&std),
        )
        .expect("the tilolang runtime");
        // The libraries the programs load, as the loader resolves them on this machine: what the
        // Tilo runtime carries for them.
        let mut libraries: Vec<PathBuf> = Vec::new();
        for program in &programs {
            let listed = std::process::Command::new("ldd")
                .arg(program)
                .output_locked()
                .expect("ldd lists a program's libraries");
            assert!(listed.status.success(), "ldd reads {}", program.display());
            for line in String::from_utf8_lossy(&listed.stdout).lines() {
                let path = line.split_once("=>").map_or(line, |(_, path)| path);
                let Some(path) = path.trim().split(" (").next().map(str::trim) else {
                    continue;
                };
                let path = PathBuf::from(path);
                if path.is_absolute() && !libraries.contains(&path) {
                    libraries.push(path);
                }
            }
        }
        // The pinned font catalog the product's bundles carry, at the `lib/fonts` the launcher
        // binds where a sandboxed app sets text: without it every app a device starts draws in no
        // font at all.
        #[cfg(unix)]
        if let Some(catalog) = tilo_ui_base::font_catalog::catalog_root() {
            let fonts = root.join("fonts");
            std::os::unix::fs::symlink(&catalog, &fonts).ok();
            libraries.push(fonts);
        }
        let tilo = version(package::DEFAULT_TILO_RUNTIME);
        runtime_bundle::build_bundle_with(
            &bundles.join(tilo),
            tilo,
            &runtime_bundle::BuildOptions {
                identity: Some(&key),
                extra_libs: &libraries,
                ..runtime_bundle::BuildOptions::default()
            },
        )
        .expect("the Tilo runtime");
        let mut listed = String::new();
        for library in &libraries {
            // The staging directory moves. Keep its font link relative and loader paths absolute.
            let library = library.strip_prefix(root).unwrap_or(library);
            writeln!(listed, "{}", library.display()).expect("writing a path into a string");
        }
        std::fs::write(root.join(LIBRARIES), listed).expect("the libraries the runtime carries");
        std::fs::write(root.join(RUNTIMES_WHOLE), trusted.display().to_string())
            .expect("the mark of whole runtimes");
    }
}

/// Take the [`runtimes`] into the store of runtimes under `store` (a device's
/// `$XDG_DATA_HOME/tilo-apps/runtimes`, where its launcher looks for the runtime an app names):
/// each version's bundle is linked into `store` rather than copied, so a device's store holds the
/// run's one build however many devices a run starts.
///
/// # Panics
/// A bundle cannot be read or linked.
pub fn install_runtimes(store: &Path) {
    let bundles = &runtimes().bundles;
    std::fs::create_dir_all(store).expect("a directory of the runtimes");
    for entry in std::fs::read_dir(bundles).expect("the runtimes' directory reads") {
        let entry = entry.expect("a runtime's entry reads");
        let target = store.join(entry.file_name());
        if target.exists() {
            continue;
        }
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(entry.path(), &target).is_ok();
        #[cfg(not(unix))]
        let linked = false;
        if !linked {
            copy_tree(&entry.path(), &target);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_app_set_produces_a_complete_build() {
        let scratch = tempfile::tempdir().unwrap();
        build_into(scratch.path(), &[]);
        assert_eq!(std::fs::read(scratch.path().join(BUILT)).unwrap(), b"");
        assert_eq!(
            std::fs::read_dir(scratch.path().join("tapps"))
                .unwrap()
                .count(),
            0
        );
        assert!(built_for(&[]).is_empty());
    }

    #[test]
    fn a_partial_build_is_never_marked_complete() {
        let scratch = tempfile::tempdir().unwrap();
        let dir = scratch.path();
        let result = std::panic::catch_unwind(|| build_into(dir, &["clocks", "no-such-app"]));
        assert!(result.is_err());
        assert!(dir.join("tapps").read_dir().unwrap().next().is_some());
        assert!(!dir.join(BUILT).exists());
    }

    #[test]
    fn a_requested_app_keeps_its_package_and_manifest() {
        let apps = built_for(&["clocks"]);
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].app, "so.tilo.clocks");
        assert!(apps[0].tapp.is_file());
        assert!(apps[0].manifest.is_file());
    }
}
