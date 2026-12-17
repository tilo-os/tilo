//! The page builder and the browser use the same engine. Ship the compiler's
//! output next to the files it came from so the first visit can fill the
//! ordinary package cache without compiling the shell on the main thread.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::Deserialize;
use serde_json::json;
use tilolang::source::BuiltPackage;
use tilolang::{Compiled, IdsLock, PackageMeta};
use wasm_bindgen::prelude::*;

use super::{Failure, Tree};
use crate::{COMPILED_CACHE, CompiledEntry, failed, merge, read_files, refused};

#[derive(Deserialize)]
struct Module {
    dir: PathBuf,
    wasm: String,
    ids: String,
}

#[derive(Deserialize)]
struct Bundle {
    files: BTreeMap<String, String>,
    modules: Vec<Module>,
    roots: BTreeMap<String, Vec<PathBuf>>,
}

/// Called by the site build with the app's normal per-package source tree.
#[wasm_bindgen]
pub fn build_startup_package(files_json: &str, root: &str) -> String {
    match read_files(files_json).and_then(|tree| tree.compile(root)) {
        Ok((built, _)) => {
            let modules: Vec<_> = built
                .into_iter()
                .map(|package| {
                    json!({
                        "dir": package.dir,
                        "wasm": STANDARD.encode(package.compiled.wasm),
                        "ids": package.compiled.ids.to_text(),
                    })
                })
                .collect();
            json!({ "ok": true, "modules": modules }).to_string()
        }
        Err(failure) => failed(&failure),
    }
}

impl Tree {
    fn restore(
        self,
        modules: Vec<Module>,
        roots: BTreeMap<String, Vec<PathBuf>>,
    ) -> Result<BTreeMap<String, CompiledEntry>, Failure> {
        let published = self.published()?;
        let mut built = BTreeMap::new();
        for Module { dir, wasm, ids } in modules {
            let source = self
                .packages
                .iter()
                .find(|(path, ..)| path == &dir)
                .ok_or_else(|| Failure::read(format!("missing sources for {}", dir.display())))?;
            let wasm = STANDARD
                .decode(wasm)
                .map_err(|error| Failure::read(error.to_string()))?;
            let meta = PackageMeta::from_wasm(&wasm)
                .ok_or_else(|| Failure::read(format!("missing metadata for {}", dir.display())))?;
            let ids = IdsLock::parse(&ids).map_err(|error| Failure::read(error.to_string()))?;
            built.insert(
                dir.clone(),
                BuiltPackage {
                    dir,
                    source: source.1.clone(),
                    compiled: Compiled { wasm, meta, ids },
                },
            );
        }
        let mut entries = BTreeMap::new();
        for (root, order) in roots {
            if order.last().is_none_or(|dir| dir != Path::new(&root)) {
                return Err(Failure::read(format!("wrong startup package for {root}")));
            }
            let mut packages = Vec::with_capacity(order.len());
            for dir in order {
                let package = built.get(&dir).ok_or_else(|| {
                    Failure::read(format!("missing startup module for {}", dir.display()))
                })?;
                packages.push(package.clone());
            }
            entries.insert(root, (packages, published.clone()));
        }
        Ok(entries)
    }
}

/// Only for the site's built-in packages served with this engine. Workspace
/// sources go through the compiler via `merge_files`. Restore the whole bundle
/// before modifying either cache so a failed load leaves the last app intact.
#[wasm_bindgen]
pub fn merge_startup_packages(bundle_json: &str) -> String {
    let bundle = match serde_json::from_str::<Bundle>(bundle_json) {
        Ok(bundle) => bundle,
        Err(error) => return refused(error.to_string()),
    };
    let restored = Tree::read(bundle.files.clone())
        .and_then(|tree| tree.restore(bundle.modules, bundle.roots));
    let compiled = match restored {
        Ok(compiled) => compiled,
        Err(failure) => return failed(&failure),
    };
    let answer = json!({"ok": true, "roots": compiled.keys().collect::<Vec<_>>()});
    merge(bundle.files);
    COMPILED_CACHE.with(|cache| cache.borrow_mut().extend(compiled));
    answer.to_string()
}
