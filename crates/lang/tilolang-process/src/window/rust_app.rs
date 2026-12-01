//! A tilolang package written in Rust, run on this machine as a program of its own: `cargo run`
//! in the crate `tilolang new --rust-app` writes.
//!
//! The crate is the package's Rust (`rust: "rust"` in its `app` header), and its program runs the
//! package the way the runtime runs every package's windows: the package's sources are compiled
//! as `tilolang build` compiles them, with what the crate declares written beside them
//! (`rust.tl`), and the window is the runtime's own ([`super::launch_spec`]). Only the Rust is
//! answered differently: by the crate linked into this program, not by the wasm module a built
//! package carries. So the program's actions, views, history, undo and agents' calls are the
//! package's own, and the package it publishes (`tilolang build`, then `tilolang package`) is the
//! same one, with the crate built for wasm.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tilolang_tilo::bundle::Bundle;
use tilolang_tilo::tilolang;

/// The crate's `#[tilolang_rust::package]` module, answering the package's Rust in this process:
/// what the wasm module a built package carries answers on a device.
struct Linked<P>(P);

impl<P: tilolang_rust::Package + Send + 'static> tilolang_engine::Provider for Linked<P> {
    fn call(&self, op: &str, input: &str) -> Result<String, String> {
        self.0.call(op, input)
    }

    fn view(&self, name: &str, input: &str) -> Result<String, String> {
        self.0.view(name, input).map(|node| node.to_json())
    }
}

/// Install the package in `dir`, whose Rust is `package` and declares `surface` (the module's
/// `SURFACE`), as the package this process runs: its declarations written beside its sources, its
/// sources compiled with their ids kept in its lock, and its Rust answered by `package`.
///
/// # Errors
///
/// The package does not read or compile, its header names no Rust crate, or a package is already
/// installed in this process.
pub fn install<P: tilolang_rust::Package + Send + 'static>(
    dir: &Path,
    surface: &str,
    package: P,
) -> Result<String, String> {
    let bundle = compile(dir, surface)?;
    let app = bundle.meta.app.clone();
    tilolang_engine::register_carried(&app, Arc::new(Linked(package)))?;
    super::install_launched(bundle).map_err(|error| error.to_string())?;
    Ok(app)
}

/// The package in `dir` compiled with what its crate declares in `surface`, as `tilolang build`
/// compiles it, and the ids its compile drew kept in its lock.
fn compile(dir: &Path, surface: &str) -> Result<Bundle, String> {
    let said = |why: String| format!("{}: {why}", dir.display());
    let source = tilolang::PackageSource::read_dir(dir).map_err(said)?;
    let rust = source.rust_crate().ok_or_else(|| {
        said("the package names no Rust crate in its `app` header (`rust: \"rust\"`)".to_owned())
    })?;
    let declared = tilolang::carried_rust::declared(surface.as_bytes(), &rust).map_err(said)?;
    tilolang::source::write_rust_declarations(dir, &rust, Some(declared))
        .map_err(|error| said(error.to_string()))?;
    let platform = tilolang_tilo::platform::platform_packages().map_err(said)?;
    let dirs: Vec<PathBuf> = tilolang::source::dependency_order_with(
        dir,
        &[],
        &tilolang::source::apps_of(&platform),
    )
    .map_err(said)?;
    let built =
        tilolang::source::compile_dirs(&dirs, &platform, &mut tilolang::OsEntropy::default())
            .map_err(|error| said(error.to_string()))?;
    for package in &built {
        tilolang::source::write_ids(package)?;
    }
    let (package, used) = built
        .split_last()
        .ok_or_else(|| said("no package was built".to_owned()))?;
    Ok(Bundle::new(
        &package.compiled,
        used.iter().map(|used| &used.compiled),
    ))
}

/// Run the package in `dir` (the crate's parent: `concat!(env!("CARGO_MANIFEST_DIR"), "/..")`)
/// with its Rust answered by `package`, which declares `surface`: its window, or a capture or a
/// drive of it (`--shots`, `--headless-drive`), as the runtime runs every package's.
pub fn run<P: tilolang_rust::Package + Send + 'static>(
    dir: impl AsRef<Path>,
    surface: &str,
    package: P,
) -> std::process::ExitCode {
    crate::engines::register_all();
    if let Err(error) = install(dir.as_ref(), surface, package) {
        eprintln!("tilolang: {error}");
        return std::process::ExitCode::from(2);
    }
    ui::launch::run_or_exit(&super::launch_spec());
    std::process::ExitCode::SUCCESS
}
