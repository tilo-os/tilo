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
