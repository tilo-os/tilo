//! What the command's tests share: the packages they build, copied into a scratch directory.

pub mod installed;

use std::path::{Path, PathBuf};

/// The packages `apps/tl`.
pub fn packages() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../apps/tl")
}

/// Resolve fixture dependencies by their declared app ids, including scenario imports.
pub fn with_used(names: &[&str]) -> Vec<String> {
    let search = [packages()];
    let published = tilolang_tilo::platform::published_packages(&search).unwrap();
    let provided = tilolang::source::apps_of(&published);
    let mut out = std::collections::BTreeSet::new();
    for name in names {
        let root = packages().join(name);
        for dir in tilolang::source::dependency_order_with(&root, &search, &provided).unwrap() {
            out.insert(dir.file_name().unwrap().to_str().unwrap().to_owned());
        }
    }
    out.into_iter().collect()
}

/// Copy the package at `from` into `to`, created.
pub fn copy_package(from: &Path, to: &Path) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_package(&entry.path(), &target);
        } else {
            std::fs::copy(entry.path(), target).unwrap();
        }
    }
}
