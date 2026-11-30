//! Portable content-addressed storage, plus the default `filesystem` service.
#![cfg_attr(
    test,
    allow(
        clippy::string_slice,
        clippy::unreachable,
        reason = "in a test these are the assertion, not a hazard"
    )
)]

#[cfg(feature = "filesystem")]
pub mod acl;
#[cfg(feature = "filesystem")]
pub mod admission;
#[cfg(feature = "filesystem")]
pub mod availability;
#[cfg(feature = "filesystem")]
pub mod cache_policy;
#[cfg(feature = "filesystem")]
pub mod caps_file;
#[cfg(all(feature = "filesystem", any(target_os = "linux", target_os = "macos")))]
pub mod change_signal;
#[cfg(feature = "filesystem")]
pub mod clock;
#[cfg(all(feature = "filesystem", target_os = "linux"))]
pub mod cloud;
pub mod content {
    //! The content format (`fs-content`), as the daemon uses it.
    //!
    //! A file version is identified by the hash of its manifest (its content
    //! id). Versions are written as size-tiered `FastCDC` chunks
    //! described by a self-contained `HashSeq` manifest.

    pub use fs_content::{
        ChunkRef, ChunkStats, ChunkTier, DecodeError, MANIFEST_PREFIX_LEN, MAX_CHUNK_LEN, Manifest,
        RangeSet, SealedChunks, Streamed, begins_manifest, build, build_reader, is_manifest,
        rebuild, whole_with,
    };

    /// Content larger than this lives in the store's file-backed area; smaller
    /// content is kept as loose blobs (its manifest and a few chunks), which is
    /// what many small files transfer and store best as.
    pub const FILE_BACKED_MIN: u64 = 1024 * 1024;

    /// Whether `manifest`'s content lives in the file-backed area.
    pub fn is_file_backed(manifest: &Manifest) -> bool {
        manifest.sealed().is_none() && manifest.total_len() > FILE_BACKED_MIN
    }

    /// `(hash, offset, len)` of every chunk, for the area's chunk index.
    pub fn chunk_locations(manifest: &Manifest) -> Vec<([u8; 32], u64, u32)> {
        manifest
            .chunks()
            .iter()
            .enumerate()
            .filter_map(|(index, chunk)| {
                let range = manifest.chunk_range(index)?;
                Some((chunk.hash, range.start, chunk.len))
            })
            .collect()
    }
}
#[cfg(feature = "filesystem")]
#[cfg(feature = "filesystem")]
#[cfg(feature = "document-media")]
pub mod document_media;
#[cfg(feature = "filesystem")]
pub mod durable_backup;
#[cfg(feature = "filesystem")]
pub mod errno;
#[cfg(feature = "filesystem")]
pub mod eviction;
#[cfg(feature = "filesystem")]
pub mod file_watch;
#[cfg(feature = "filesystem")]
pub mod fs;
#[cfg(all(feature = "filesystem", any(target_os = "linux", target_os = "macos")))]
pub mod fuse_session;
#[cfg(feature = "filesystem")]
pub mod hydration;
#[cfg(feature = "filesystem")]
pub mod identity;
#[cfg(feature = "filesystem")]
#[cfg(feature = "filesystem")]
pub mod kept_documents;
#[cfg(feature = "filesystem")]
#[cfg(feature = "filesystem")]
pub mod namespace;
#[cfg(feature = "filesystem")]
pub mod namespace_persist;
#[cfg(all(feature = "filesystem", target_os = "linux"))]
pub mod native;
#[cfg(feature = "filesystem")]
pub mod node;
#[cfg(feature = "document-media")]
pub mod public_content;
mod redb_open;
#[cfg(feature = "filesystem")]
mod rich_metadata;
#[cfg(feature = "filesystem")]
pub mod smart;
#[cfg(feature = "filesystem")]
pub mod smart_monitor;
#[cfg(feature = "filesystem")]
pub mod storage;
pub mod store;
/// The workspace's folder where nothing mounts it: Windows', Android's, where an app mounts
/// nothing, and macOS's while its file provider extension cannot yet write one; built for the
/// unit tests that keep it honest on any host too.
#[cfg(all(
    feature = "filesystem",
    any(target_os = "macos", target_os = "android", windows, test)
))]
pub mod sync_folder;
#[cfg(feature = "filesystem")]
pub mod thumbs;
/// Keeping a namespace of that tree converged with a peer's records of it.
#[cfg(feature = "tree-sync")]
pub mod tree_sync;
/// The plain directory a workspace's folder is mounted over, and what was written into it.
#[cfg(all(feature = "filesystem", target_os = "linux"))]
pub mod underneath;
#[cfg(feature = "filesystem")]
pub mod unsaved;
#[cfg(feature = "filesystem")]
pub mod writer;

// The tilo-doc conflict merge decodes peer versions in Automerge workers.
#[cfg(test)]
#[cfg(feature = "filesystem")]
tilo_automerge_isolate::test_worker!();

#[cfg(feature = "filesystem")]
pub use acl::{Access, AclEntry, AclHandle, IdentityKey, WorkspaceAcl};
#[cfg(feature = "filesystem")]
pub use availability::AvailabilityRegistry;
#[cfg(feature = "filesystem")]
pub use caps_file::{CapabilityFile, CapsError, Refresh};
#[cfg(feature = "filesystem")]
pub use fs::{QuickFS, WrittenContent};
#[cfg(feature = "filesystem")]
pub use hydration::Hydrator;
#[cfg(feature = "filesystem")]
pub use identity::{
    CertifiedIdentityError, PeerCredentials, device_public_key, identity_paths,
    load_certified_mount_identity, load_certified_mount_identity_once_valid,
};
#[cfg(feature = "filesystem")]
#[cfg(feature = "filesystem")]
pub use namespace::{Namespace, ROOT_INO};
#[cfg(feature = "filesystem")]
pub use smart::Heuristics;
pub use store::ContentStore;
#[cfg(feature = "filesystem")]
pub use store::StoreEvictionError;
#[cfg(feature = "filesystem")]
pub use thumbs::ThumbProvider;
#[cfg(test)]
#[cfg(all(target_os = "macos", feature = "filesystem"))]
mod native_mount_selection_tests {
    #[test]
    fn unselected_native_mount_fails_without_mounting() {
        struct EmptyFilesystem;
        impl fuser::Filesystem for EmptyFilesystem {}
        let mountpoint = tempfile::tempdir().unwrap();
        let result = fuser::Session::new(
            EmptyFilesystem,
            mountpoint.path(),
            &fuser::Config::default(),
        );
        let Err(error) = result else {
            panic!("native mounting must remain unavailable")
        };
        assert_eq!(error.kind(), std::io::ErrorKind::Other);
        assert_eq!(
            error.to_string(),
            "Mount is not enabled; this is test-only configuration"
        );
        assert_eq!(std::fs::read_dir(mountpoint.path()).unwrap().count(), 0);
    }
}

#[cfg(test)]
mod test_bytes {
    pub(crate) fn pseudo(len: usize, seed: u64) -> Vec<u8> {
        let mut x = seed | 1;
        (0..len)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                x.to_le_bytes()[0]
            })
            .collect()
    }
}
