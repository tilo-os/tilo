//! What the policy reads of every app's committed catalogue entry (`fleet.json`, beside a native
//! app's manifest or a tilolang package's `app.tl`): whose its windows are and which of its kinds
//! of record are sealed. The rest of the entry is `fleet_catalogue`'s to read.
//!
//! The entries are the `fleet.json` files the app directories hold, in the order the fleet reads
//! them, found by listing those directories at build time. Those files are what it watches, and
//! the app directories' own listing entries beside them, so an app added or removed reruns it.
//! A file inside an app does not: only that app's directory and entry change.

use std::env;
use std::error::Error;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The fields of an app's entry the policy reads.
#[derive(Deserialize)]
struct Entry {
    id: String,
    windows_personal: bool,
    #[serde(default)]
    window_page: bool,
    #[serde(default)]
    sealed: Vec<String>,
    /// Whether search and the Store offer it.
    listed: bool,
}

fn main() -> Result<(), Box<dyn Error>> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let mut entries = Vec::new();
    // A packaged crate carries no apps and compiles none.
    if root.join("apps").is_dir() {
        for file in entries_of(&root) {
            println!("cargo::rerun-if-changed={}", file.display());
            let text = fs::read_to_string(&file)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            let entry: Entry = serde_json::from_str(&text)
                .map_err(|error| format!("{}: {error}", file.display()))?;
            entries.push(entry);
        }
    }
    let listed: Vec<&Entry> = entries.iter().filter(|entry| entry.listed).collect();
    let mut out = String::from("// Gathered by app-fleet's build script. Not edited by hand.\n\n");
    out.push_str("pub(super) const OWN_WINDOWS: &[&str] = &[");
    for entry in listed.iter().filter(|entry| entry.windows_personal) {
        write!(out, "{:?}, ", entry.id)?;
    }
    out.push_str("];\npub(super) const PAGE_WINDOWS: &[&str] = &[");
    for entry in entries.iter().filter(|entry| entry.window_page) {
        write!(out, "{:?}, ", entry.id)?;
    }
    out.push_str("];\npub(super) const SEALED_KINDS: &[(&str, &str)] = &[");
    for entry in &entries {
        for kind in &entry.sealed {
            write!(out, "({:?}, {kind:?}), ", entry.id)?;
        }
    }
    out.push_str("];\n");
    fs::write(Path::new(&env::var("OUT_DIR")?).join("kinds.rs"), out)?;
    Ok(())
}

/// Every app's committed catalogue entry, in the order the fleet reads them: a native app's
/// under `apps`, a tilolang package's under `apps/tl`.
///
/// Each app directory is watched, so an entry an app gains or loses reruns this script; a file
/// changed inside one reruns it through the entry's own path, which the caller watches.
fn entries_of(root: &Path) -> Vec<PathBuf> {
    let apps = root.join("apps");
    // The containers are watched for a new app's directory; each app's own directory for the
    // entry it gains or loses.
    println!("cargo::rerun-if-changed={}", apps.display());
    println!("cargo::rerun-if-changed={}", apps.join("tl").display());
    let mut files = Vec::new();
    for dir in dirs(&apps).into_iter().chain(dirs(&apps.join("tl"))) {
        println!("cargo::rerun-if-changed={}", dir.display());
        let file = dir.join("fleet.json");
        if file.is_file() {
            files.push(file);
        }
    }
    files
}

/// The directories under `dir`, in the order files sort; none when `dir` does not exist.
fn dirs(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}
