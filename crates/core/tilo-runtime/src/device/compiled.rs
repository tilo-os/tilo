//! The device's one wasm compiler, as the daemon's processes use it: the cache of modules
//! compiled ahead of time, which an install fills ([`package_actions::compiled`]) and every
//! runtime reads.
//!
//! A module a device runs is compiled once, by the install that brought it, and never by the
//! program that runs it (`tilo-wasm-aot`). The store is the one the launcher grants read-only to
//! app sandboxes, under the device's data home, so a program reads the machine code its device
//! installed and nothing else writes it.

use std::sync::Arc;

/// The machine code `parts` run from, as a hand-over finds it: each part the cache holds now.
/// A part it does not hold is left empty — the host runs it on the interpreter this time — and
/// compiled on a thread of its own for the next hand-over, so no open waits for a compile.
/// Answers the entries, one per part, and how many came from the cache.
pub(crate) fn at_open(cache: &Arc<tilo_wasm_aot::Cache>, parts: &[&[u8]]) -> (Vec<Vec<u8>>, usize) {
    let entries: Vec<Vec<u8>> = parts
        .iter()
        .map(|part| cache.kept(part).unwrap_or_default())
        .collect();
    let cached = entries.iter().filter(|entry| !entry.is_empty()).count();
    if cached < parts.len() {
        let cold: Vec<Vec<u8>> = parts
            .iter()
            .zip(entries.iter())
            .filter(|(_, entry)| entry.is_empty())
            .map(|(part, _)| (*part).to_vec())
            .collect();
        let cache = Arc::clone(cache);
        let compiling = std::thread::Builder::new()
            .name("tilolang-compile".into())
            .spawn(move || {
                for part in &cold {
                    let _ = cache.ensure(part);
                }
            });
        if let Err(error) = compiling {
            tracing::warn!(%error, "no thread compiles the module this device lacks");
        }
    }
    (entries, cached)
}
