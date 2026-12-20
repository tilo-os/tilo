//! The device's one wasm compiler: the cache of modules compiled ahead of time, which an
//! install fills and every runtime reads.
//!
//! A module an install brings is compiled once, here, and never by the program that runs it
//! (`tilo-wasm-aot`). One install path serves the device's daemon, the offline store an image
//! build or a session writes and the app command line alike: the change installs and compiles,
//! so no path leaves the next open to compile what it installed.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// The directory, under the device's data home, the compiled modules are kept in: the one a
/// launcher mounts read-only for the processes that run them.
pub const DIR: &str = "tilolang-compiled";

/// The compiler for the device whose data home is `data_home`, made once for the life of the
/// process: an install, a handover and a task's catalogue all compile on the same warm engine
/// and into the same store. `None` when this build has no compiler, or the device cannot make
/// the engine; every module then runs on the interpreter.
pub fn compiler_in(data_home: &Path) -> Option<Arc<tilo_wasm_aot::Cache>> {
    static COMPILERS: OnceLock<Mutex<BTreeMap<PathBuf, Option<Arc<tilo_wasm_aot::Cache>>>>> =
        OnceLock::new();
    let dir = data_home.join(DIR);
    let mut compilers = COMPILERS
        .get_or_init(|| Mutex::new(BTreeMap::new()))
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    compilers
        .entry(dir.clone())
        .or_insert_with(|| match tilo_wasm_aot::Cache::at(&dir) {
            Ok(cache) => Some(Arc::new(cache)),
            Err(error) => {
                tracing::warn!(
                    %error,
                    dir = %dir.display(),
                    "this device compiles no tilolang module: every module runs on the interpreter"
                );
                None
            }
        })
        .clone()
}

/// The compiler of this device: the data home the launcher mounts the compiled modules from.
#[must_use]
pub fn compiler() -> Option<Arc<tilo_wasm_aot::Cache>> {
    compiler_in(&tilo_paths::data_dir()?)
}

/// The modules an installed package's payload at `payload` runs: the tilolang module and the
/// modules it links (`app.wasm`, `imports/*.wasm`), and the painter modules a theme bundle
/// ships beside its document (`<set>.wasm` at the payload's root). Each is compiled before
/// anything runs it.
#[must_use]
pub fn payload_modules(payload: &Path) -> Vec<Vec<u8>> {
    let mut modules = Vec::new();
    if let Ok(wasm) = std::fs::read(payload.join("app.wasm")) {
        modules.push(wasm);
    }
    let mut imported: Vec<PathBuf> = match std::fs::read_dir(payload.join("imports")) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("wasm"))
            })
            .collect(),
        Err(_) => Vec::new(),
    };
    imported.sort();
    modules.extend(imported.iter().filter_map(|path| std::fs::read(path).ok()));
    // A theme bundle's document and its sets share the payload's root: a set is a module the
    // toolkit loads to draw the theme, and it compiles like any other.
    if payload.join("theme.json").is_file()
        && let Ok(entries) = std::fs::read_dir(payload)
    {
        let mut sets: Vec<PathBuf> = entries
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("wasm"))
                    && path.file_name().is_none_or(|name| name != "app.wasm")
            })
            .collect();
        sets.sort();
        modules.extend(sets.iter().filter_map(|path| std::fs::read(path).ok()));
    }
    modules
}

/// The modules an installed package runs, as the host that runs it reads them: the package's own
/// ([`payload_modules`]) and the standard library of the runtime its code names, which the
/// runtime bundle under `runtimes` carries rather than the package. Each is compiled for this
/// device once, so no hand-over compiles any.
#[must_use]
pub fn module_parts(manifest: &Path, payload: &Path, runtimes: &Path) -> Vec<Vec<u8>> {
    let mut modules = payload_modules(payload);
    let runtime = launcher::manifest::read_manifest(manifest)
        .ok()
        .and_then(|manifest| {
            launcher::manifest::code_runtime(&manifest, payload).map(str::to_owned)
        });
    if let Some(runtime) = runtime
        && let Some((_, version)) = runtime.split_once('/')
        && let Ok(std) = std::fs::read(
            runtimes
                .join(version)
                .join(runtime_portal::process_link::STD_FILE),
        )
        && !modules.contains(&std)
    {
        modules.push(std);
    }
    modules
}

/// Whether a compile is one something waits on, or work for later.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// An install, or anything else a person or a program waits on: each module takes its turn,
    /// so a module compiles once and the rest read it.
    Now,
    /// Work for later, at idle priority: a module is compiled without taking its turn, so an
    /// open that needs it meanwhile compiles it at its own priority instead of waiting behind
    /// this ([`tilo_wasm_aot::Cache::prepare`]).
    Idle,
}

/// Compile `package`'s modules into `cache`: the ones it does not hold yet, side by side, or at
/// `pace`. A module that does not compile is said and left to run interpreted. Answers how many
/// modules the package carries and how many the cache lacked, so a caller can say what an
/// install or an open compiled.
pub fn compile_package(
    cache: &tilo_wasm_aot::Cache,
    pace: Pace,
    app: &str,
    manifest: &Path,
    payload: &Path,
    runtimes: &Path,
) -> (usize, usize) {
    let modules = module_parts(manifest, payload, runtimes);
    if modules.is_empty() {
        return (0, 0);
    }
    let cold = modules
        .iter()
        .filter(|module| cache.kept(module).is_none())
        .count();
    let parts: Vec<&[u8]> = modules.iter().map(Vec::as_slice).collect();
    let began = std::time::Instant::now();
    let entries = match pace {
        Pace::Now => cache.ensure_all(&parts),
        Pace::Idle => parts.iter().map(|part| cache.prepare(part)).collect(),
    };
    for (index, entry) in entries.iter().enumerate() {
        if let Err(error) = entry {
            tracing::warn!(
                app,
                module = index,
                %error,
                "an installed module is not compiled for this device: it runs interpreted"
            );
        }
    }
    let took_us = began.elapsed().as_micros();
    if cold == 0 {
        tracing::debug!(
            app,
            modules = parts.len(),
            took_us,
            "an installed package's modules are compiled for this device"
        );
    } else {
        tracing::info!(
            app,
            modules = parts.len(),
            cold,
            took_us,
            "an installed package's modules are compiled for this device"
        );
    }
    (parts.len(), cold)
}

/// Compile every package the store at `root` holds into this device's cache, at `pace`: a store
/// whose cache was cleared, or one another process filled, is machine code by the time its first
/// open asks rather than a parse the running app pays for. A module the cache already holds is a
/// lookup, and one the runtime carries afresh — an OS update's standard library — is compiled.
pub fn compile_installed(root: &Path, pace: Pace) {
    let Some(compiler) = compiler() else {
        return;
    };
    let catalog = package_store::Catalog::at(root, package_store::SystemStore::from_env());
    let Ok(packages) = catalog.list() else {
        return;
    };
    let runtimes = runtime_bundle::bundle_root().unwrap_or_default();
    for package in packages {
        compile_package(
            &compiler,
            pace,
            &package.id,
            &package.manifest_path,
            &package.payload_root,
            &runtimes,
        );
    }
}

/// Compile every package the store at `root` holds that `before` did not, `before` being the
/// package ids and roots it had before a change: what an install brought is machine code by the
/// time anything opens it, whichever program made the change.
pub(crate) fn compile_new_installed(
    target: &crate::Target<'_>,
    before: &std::collections::BTreeSet<String>,
) {
    let Some(compiler) = compiler() else {
        return;
    };
    let Ok(packages) = target.catalog.list() else {
        return;
    };
    let runtimes = runtime_bundle::bundle_root().unwrap_or_default();
    for package in packages {
        if before.contains(&format!("{}:{}", package.id, package.package_id_hex)) {
            continue;
        }
        compile_package(
            &compiler,
            Pace::Now,
            &package.id,
            &package.manifest_path,
            &package.payload_root,
            &runtimes,
        );
    }
}

/// The packages `target`'s catalog holds now, as `id:root` lines: what a change that installs is
/// compared against, to find what it brought.
pub(crate) fn installed_ids(target: &crate::Target<'_>) -> std::collections::BTreeSet<String> {
    target
        .catalog
        .list()
        .map(|packages| {
            packages
                .into_iter()
                .map(|package| format!("{}:{}", package.id, package.package_id_hex))
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn the_installer_keeps_a_compiled_module_after_refusing_invalid_input() {
    let home = tempfile::tempdir().unwrap();
    let cache = compiler_in(home.path()).expect("the installer has its compiler");
    let module = b"\0asm\x01\0\0\0";
    assert!(cache.ensure(b"not wasm").is_err());
    let entry = cache.ensure(module).unwrap();
    assert!(tilo_wasm_aot::open_for(&entry, module).is_ok());
    assert!(tilo_wasm_aot::open_for(&entry, b"another module").is_err());
    assert_eq!(cache.kept(module), Some(entry));
}
