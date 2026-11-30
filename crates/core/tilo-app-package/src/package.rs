//! The signed metadata of one package: the three small blobs a package is
//! without its payload bytes.

use crate::blobs::{BlobHash, Collection, CollectionDecodeError};
use crate::id::PackageId;
use crate::manifest::{Manifest, ManifestParseError};
use crate::signed::{SignedRoot, SignedRootError};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageMeta {
    pub id: PackageId,
    pub root: SignedRoot,
    pub manifest: Manifest,
    pub collection: Collection,
    pub manifest_bytes: Vec<u8>,
    pub collection_bytes: Vec<u8>,
}

#[derive(Debug, thiserror::Error)]
pub enum MetaError {
    #[error("signed root: {0}")]
    SignedRoot(#[from] SignedRootError),
    #[error("signed root hashes to {found}, not the expected {expected}")]
    IdMismatch {
        expected: PackageId,
        found: PackageId,
    },
    #[error("manifest does not hash to the value the signed root commits to")]
    ManifestHashMismatch,
    #[error("payload collection does not hash to the value the signed root commits to")]
    CollectionHashMismatch,
    #[error("manifest is not UTF-8")]
    ManifestNotUtf8,
    #[error("manifest: {0}")]
    Manifest(#[from] ManifestParseError),
    #[error("payload collection: {0}")]
    Collection(#[from] CollectionDecodeError),
    #[error("payload path {0:?} is absolute or escapes the payload root")]
    UnsafePath(String),
    #[error("the package uses {app}: {reason}")]
    ImportPin { app: String, reason: String },
}

/// Where a package's payload keeps the compiled module of an app it uses.
#[must_use]
pub fn import_path(app: &str) -> String {
    format!("imports/{app}.wasm")
}

/// An app a package runs the code of, pinned by its manifest's `[uses]`: the exact module it was
/// built against, at [`import_path`] in the payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PinnedImport {
    pub app: String,
    pub module: BlobHash,
}

impl PackageMeta {
    pub fn from_parts(
        id: PackageId,
        signed_root: &[u8],
        manifest_bytes: Vec<u8>,
        collection_bytes: Vec<u8>,
    ) -> Result<Self, MetaError> {
        let root = SignedRoot::decode(signed_root)?;
        let found = root.package_id();
        if found != id {
            return Err(MetaError::IdMismatch {
                expected: id,
                found,
            });
        }
        Self::from_root(root, manifest_bytes, collection_bytes)
    }

    pub fn from_root(
        root: SignedRoot,
        manifest_bytes: Vec<u8>,
        collection_bytes: Vec<u8>,
    ) -> Result<Self, MetaError> {
        if BlobHash::of(&manifest_bytes) != root.manifest_hash {
            return Err(MetaError::ManifestHashMismatch);
        }
        if BlobHash::of(&collection_bytes) != root.payload_root_hash {
            return Err(MetaError::CollectionHashMismatch);
        }
        let text = std::str::from_utf8(&manifest_bytes).map_err(|_| MetaError::ManifestNotUtf8)?;
        let manifest = Manifest::from_toml_str(text)?;
        let collection = Collection::decode(&collection_bytes)?;
        if let Some(path) = collection.entries.keys().find(|path| !is_safe_path(path)) {
            return Err(MetaError::UnsafePath(path.clone()));
        }
        check_pins(&manifest, &collection)?;
        Ok(Self {
            id: root.package_id(),
            root,
            manifest,
            collection,
            manifest_bytes,
            collection_bytes,
        })
    }

    pub fn signed_root_bytes(&self) -> [u8; crate::SIGNED_ROOT_LEN] {
        self.root.encode()
    }

    pub fn publisher(&self) -> [u8; 32] {
        self.root.publisher_identity
    }

    pub fn payload_hashes(&self) -> std::collections::BTreeSet<BlobHash> {
        self.collection.entries.values().copied().collect()
    }

    /// The apps this package runs the code of, each with the module its manifest pins
    /// ([`Manifest::uses`]), checked against the collection when the metadata was read.
    pub fn pinned_imports(&self) -> Vec<PinnedImport> {
        self.manifest
            .uses
            .iter()
            .filter_map(|(app, hex)| {
                Some(PinnedImport {
                    app: app.clone(),
                    module: BlobHash::from_hex(hex)?,
                })
            })
            .collect()
    }

    /// The payload blobs a `.tapp` of this package leaves out: the modules of its pinned imports
    /// that no other payload file has the bytes of. An install takes them from its store, or
    /// fetches them as it fetches a thin package's blobs.
    pub fn left_out_blobs(&self) -> std::collections::BTreeSet<BlobHash> {
        let pinned: std::collections::BTreeMap<String, BlobHash> = self
            .pinned_imports()
            .into_iter()
            .map(|import| (import_path(&import.app), import.module))
            .collect();
        let own: std::collections::BTreeSet<BlobHash> = self
            .collection
            .entries
            .iter()
            .filter(|(path, _)| !pinned.contains_key(*path))
            .map(|(_, hash)| *hash)
            .collect();
        pinned
            .into_values()
            .filter(|hash| !own.contains(hash))
            .collect()
    }

    pub fn executable_path(&self) -> Option<String> {
        match self.manifest.package.kind {
            crate::Kind::App | crate::Kind::Service | crate::Kind::Runtime => self
                .manifest
                .entrypoint
                .as_ref()
                .and_then(|entry| entry.bin.to_str())
                .map(|path| path.trim_start_matches("./").replace('\\', "/")),
            _ => None,
        }
    }

    /// Every file of the payload that runs as a program: the entrypoint's binary
    /// ([`Self::executable_path`]) and the native part's program for each target.
    pub fn executable_paths(&self) -> Vec<String> {
        let mut paths: Vec<String> = self.executable_path().into_iter().collect();
        paths.extend(
            self.manifest
                .native
                .programs
                .values()
                .filter_map(|path| path.to_str())
                .map(|path| path.trim_start_matches("./").replace('\\', "/")),
        );
        paths
    }
}

/// A collection path is relative, non-empty, and has no `..`, `.` or empty
/// segments, so joining it under a directory cannot leave that directory.
/// Every pin of `manifest`'s `[uses]` names a BLAKE3 hash, and the payload carries that very
/// module at the app's [`import_path`]: what the package runs is what it pins.
fn check_pins(manifest: &Manifest, collection: &Collection) -> Result<(), MetaError> {
    for (app, hex) in &manifest.uses {
        let refused = |reason: String| MetaError::ImportPin {
            app: app.clone(),
            reason,
        };
        let pinned = BlobHash::from_hex(hex)
            .ok_or_else(|| refused(format!("its pin {hex:?} is not a BLAKE3 hash")))?;
        let path = import_path(app);
        if !is_safe_path(&path) {
            return Err(refused("its id is no app id".to_owned()));
        }
        match collection.entries.get(&path) {
            Some(carried) if *carried == pinned => {}
            Some(carried) => {
                return Err(refused(format!(
                    "the payload's {path} is {carried}, not the pinned {pinned}"
                )));
            }
            None => {
                return Err(refused(format!(
                    "the payload has no {path} for the pinned {pinned}"
                )));
            }
        }
    }
    Ok(())
}

pub fn is_safe_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.contains('\\')
        && !path.contains('\0')
        && path
            .split('/')
            .all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsafe_paths_are_refused() {
        for path in ["", "/etc/passwd", "a/../b", "a//b", "./a", "a\\b", ".."] {
            assert!(!is_safe_path(path), "{path:?} must be refused");
        }
        for path in ["bin/app", "share/icons/app.png", "a.b/c..d"] {
            assert!(is_safe_path(path), "{path:?} must be accepted");
        }
    }
}
