//! Proving an installed package is still the package that was installed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use ed25519_dalek::{Signature, Verifier, VerifyingKey};
use tilo_app_package::{BlobHash, Collection, SignedRoot};

use crate::layout::{COLLECTION_FILE, MANIFEST_FILE, SIGNED_ROOT_FILE};
use crate::registry::InstalledPackage;

#[derive(Debug, thiserror::Error)]
pub enum IntegrityError {
    #[error(
        "no integrity record for {0} — it was installed before integrity records existed, or the record was deleted. Reinstall to create one."
    )]
    NoRecord(String),
    #[error("reading package integrity data at {path}: {source}")]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error(
        "the recorded signed root does not hash to the package id — the record itself was tampered with"
    )]
    RootIdMismatch,
    #[error("recorded signed root is malformed: {0}")]
    RootMalformed(String),
    #[error("recorded package root is not signed")]
    RootUnsigned,
    #[error("recorded package publisher key is invalid")]
    InvalidPublisherKey,
    #[error("recorded package signature is invalid")]
    RootSignatureMismatch,
    #[error("recorded manifest does not match the hash the signature covers")]
    ManifestMismatch,
    #[error("installed manifest differs from the signed manifest record")]
    InstalledManifestMismatch,
    #[error("recorded payload collection does not match the hash the signature covers")]
    CollectionMismatch,
    #[error("payload collection is malformed: {0}")]
    CollectionMalformed(String),
}

/// A file in the payload that no longer matches what was installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileFault {
    Missing(String),
    /// Present, but its bytes hash to something else.
    Modified(String),
    Unreadable {
        path: String,
        detail: String,
    },
}

impl std::fmt::Display for FileFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FileFault::Missing(p) => write!(f, "missing:  {p}"),
            FileFault::Modified(p) => write!(f, "modified: {p}"),
            FileFault::Unreadable { path, detail } => {
                write!(f, "unreadable: {path} ({detail})")
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub files_checked: usize,
    /// How many of them were read and hashed: the rest an earlier verification proved, and
    /// they have not changed on disk since ([`verify_recorded`]).
    pub files_read: usize,
    pub faults: Vec<FileFault>,
    /// Files present in the payload directory that the collection does not
    /// name. Reported, not failed: the launcher only executes what the
    /// manifest names, and a stray file is a strong signal without being
    /// proof of tampering.
    pub unexpected: Vec<String>,
}

impl Report {
    pub fn is_intact(&self) -> bool {
        self.faults.is_empty()
    }
}

/// The recorded metadata of one package, with its hash chain checked.
#[derive(Debug, Clone)]
pub struct Record {
    pub root: SignedRoot,
    pub manifest_bytes: Vec<u8>,
    pub collection: Collection,
}

/// Where `package`'s record lives: the metadata directory the manifest
/// sits in or, for a payload tree that carries no record of its own,
/// [`detached_record_dir`].
pub fn record_dir(package: &InstalledPackage) -> PathBuf {
    if let Some(dir) = package.manifest_path.parent()
        && dir.join(SIGNED_ROOT_FILE).is_file()
    {
        return dir.to_path_buf();
    }
    let store = package
        .payload_root
        .parent()
        .and_then(Path::parent)
        .unwrap_or_else(|| Path::new("/"));
    detached_record_dir(store, &package.id)
}

/// Whether `package`'s signed record is at a package format this build
/// reads ([`tilo_app_package::tapp::READABLE_FORMATS`]). One at any other
/// format was installed by another Tilo build: its next install replaces it
/// whatever its version, and until then it is behind
/// ([`crate::interfaces::unmet_at`]).
#[must_use]
pub fn record_current(package: &InstalledPackage) -> bool {
    std::fs::read(record_dir(package).join(SIGNED_ROOT_FILE))
        .ok()
        .and_then(|bytes| SignedRoot::format_of(&bytes))
        .is_some_and(|format| tilo_app_package::tapp::READABLE_FORMATS.contains(&format))
}

/// A record kept apart from its payload tree, at `<store>/integrity/<app id>`.
/// The managed workspace agent keeps its signed root, manifest and collection
/// here.
pub fn detached_record_dir(store_root: &Path, app_id: &str) -> PathBuf {
    store_root.join("integrity").join(sanitise(app_id))
}

/// An app id comes from a manifest, so it is untrusted input like any
/// other path component.
fn sanitise(raw: &str) -> String {
    let mapped: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    if mapped.is_empty() || mapped.chars().all(|c| c == '.') {
        return format!("pkg_{}", BlobHash::of(raw.as_bytes()).to_hex());
    }
    mapped
}

/// Read and check the record in `dir` against `package_id_hex`: identity,
/// signature, and both hashes the signature covers.
pub fn read_record(
    dir: &Path,
    app_id: &str,
    package_id_hex: &str,
) -> Result<Record, IntegrityError> {
    if !dir.join(SIGNED_ROOT_FILE).is_file() {
        return Err(IntegrityError::NoRecord(app_id.to_string()));
    }
    let read = |name: &str| -> Result<Vec<u8>, IntegrityError> {
        let path = dir.join(name);
        std::fs::read(&path).map_err(|source| IntegrityError::Read { path, source })
    };
    let signed_bytes = read(SIGNED_ROOT_FILE)?;
    let manifest_bytes = read(MANIFEST_FILE)?;
    let collection_bytes = read(COLLECTION_FILE)?;

    // The record names the package it claims to — without this, swapping it
    // for another package's record would make any payload "verify".
    if !BlobHash::of(&signed_bytes)
        .to_hex()
        .eq_ignore_ascii_case(package_id_hex)
    {
        return Err(IntegrityError::RootIdMismatch);
    }
    let root = SignedRoot::decode(&signed_bytes)
        .map_err(|e| IntegrityError::RootMalformed(e.to_string()))?;
    check_signature(&root)?;
    if BlobHash::of(&manifest_bytes) != root.manifest_hash {
        return Err(IntegrityError::ManifestMismatch);
    }
    if BlobHash::of(&collection_bytes) != root.payload_root_hash {
        return Err(IntegrityError::CollectionMismatch);
    }
    let collection = Collection::decode(&collection_bytes)
        .map_err(|e| IntegrityError::CollectionMalformed(e.to_string()))?;
    Ok(Record {
        root,
        manifest_bytes,
        collection,
    })
}

/// The payload collection the record in `dir` names, decoded without
/// replaying the signature chain. For accounting and garbage collection
/// only — never for trust: nothing here proves the collection is the one
/// the publisher signed. [`read_record`] and [`verify`] are the checks.
///
/// # Errors
///
/// Returns [`IntegrityError::Read`] when the collection cannot be read and
/// [`IntegrityError::CollectionMalformed`] when it does not decode.
pub fn read_collection(dir: &Path) -> Result<Collection, IntegrityError> {
    let path = dir.join(COLLECTION_FILE);
    let bytes = std::fs::read(&path).map_err(|source| IntegrityError::Read { path, source })?;
    Collection::decode(&bytes).map_err(|e| IntegrityError::CollectionMalformed(e.to_string()))
}

fn check_signature(root: &SignedRoot) -> Result<(), IntegrityError> {
    let signature = root.signature.ok_or(IntegrityError::RootUnsigned)?;
    let publisher = VerifyingKey::from_bytes(&root.publisher_identity)
        .map_err(|_| IntegrityError::InvalidPublisherKey)?;
    publisher
        .verify(&root.signing_bytes(), &Signature::from_bytes(&signature))
        .map_err(|_| IntegrityError::RootSignatureMismatch)
}

/// Replay the whole chain for `package`: its record, the manifest the
/// launcher reads, and every payload file under `payload_root` (normally
/// `package.payload_root`; a caller that copied the tree passes the copy).
///
/// # Errors
///
/// Returns an [`IntegrityError`] when the record is missing or broken, or
/// the installed manifest differs from the signed one, or the payload tree
/// cannot be enumerated. File-level damage is
/// reported in the [`Report`], not as an error.
pub fn verify(package: &InstalledPackage, payload_root: &Path) -> Result<Report, IntegrityError> {
    verify_recorded(package, payload_root, None)
}

/// [`verify`] on a launch's path: reads no payload byte an earlier verification of the same
/// package already proved.
///
/// The signed record, the installed manifest and the payload's listing are checked as
/// [`verify`] checks them on every call. A payload file is accepted unread only when `records`
/// holds a record of this package id (the hash of its signed root, so of every byte it ships)
/// with the same device, inode, size, modification and change time the file has now
/// ([`runtime_bundle::record`], which keeps the runtime bundles' records the same way):
/// rewriting, replacing or back-dating a file moves one of those, and no unprivileged process
/// can set a change time back. Every other file is hashed, and a verification that proved every
/// file is recorded in `records`, a directory no sandboxed app can write. `None` neither trusts
/// nor writes a record.
///
/// # Errors
///
/// Everything [`verify`] returns.
pub fn verify_recorded(
    package: &InstalledPackage,
    payload_root: &Path,
    records: Option<&Path>,
) -> Result<Report, IntegrityError> {
    use runtime_bundle::record::{FileIdentity, VerificationRecord};
    let record = read_record(&record_dir(package), &package.id, &package.package_id_hex)?;
    let installed_manifest =
        std::fs::read(&package.manifest_path).map_err(|source| IntegrityError::Read {
            path: package.manifest_path.clone(),
            source,
        })?;
    if installed_manifest != record.manifest_bytes {
        return Err(IntegrityError::InstalledManifestMismatch);
    }
    // Only a record proven for this payload root is evidence: a copy of the tree elsewhere has
    // other inodes, and its record is its own.
    let proven = records.and_then(|dir| VerificationRecord::read(dir, &package.package_id_hex));
    let mut identities = Vec::new();
    let mut faults = Vec::new();
    let mut files_read: usize = 0;
    for (rel, hash) in &record.collection.entries {
        let path = payload_root.join(rel);
        // Taken before the bytes are read: a write during the read moves the change time past
        // what is recorded, and the next launch reads the file again.
        let now = FileIdentity::of_path(&path).ok().flatten();
        if let (Some(proven), Some(now)) = (&proven, now)
            && proven.holds(rel, now)
        {
            identities.push((rel.clone(), now));
            continue;
        }
        files_read = files_read.saturating_add(1);
        match std::fs::File::open(&path).and_then(|mut file| BlobHash::of_reader(&mut file)) {
            Ok((actual, _)) if actual == *hash => {
                if let Some(now) = now {
                    identities.push((rel.clone(), now));
                }
            }
            Ok(_) => faults.push(FileFault::Modified(rel.clone())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                faults.push(FileFault::Missing(rel.clone()));
            }
            Err(e) => faults.push(FileFault::Unreadable {
                path: rel.clone(),
                detail: e.to_string(),
            }),
        }
    }

    // A manifest kept inside the tree (the pre-content-store layout) is the
    // installer's, not a stray file.
    let manifest_rel = package
        .manifest_path
        .strip_prefix(&package.payload_root)
        .ok()
        .map(|rel| rel.to_string_lossy().replace('\\', "/"));
    let expected: BTreeSet<&str> = record
        .collection
        .entries
        .keys()
        .map(String::as_str)
        .chain(manifest_rel.as_deref())
        .collect();
    let mut unexpected = Vec::new();
    collect_unexpected(payload_root, payload_root, &expected, &mut unexpected)?;
    unexpected.sort();

    let files_checked = record.collection.entries.len();
    if let Some(dir) = records
        && faults.is_empty()
        && identities.len() == files_checked
    {
        let fresh = VerificationRecord::new(&package.package_id_hex, identities);
        // The package is verified either way; a record that cannot be written costs the next
        // launch the reads this one made.
        if proven.as_ref() != Some(&fresh) {
            fresh.write(dir).ok();
        }
    }
    Ok(Report {
        files_checked,
        files_read,
        faults,
        unexpected,
    })
}

/// Everything under the payload root the collection does not name.
fn collect_unexpected(
    root: &Path,
    dir: &Path,
    expected: &BTreeSet<&str>,
    out: &mut Vec<String>,
) -> Result<(), IntegrityError> {
    let read_error = |source| IntegrityError::Read {
        path: dir.to_path_buf(),
        source,
    };
    let entries = std::fs::read_dir(dir).map_err(read_error)?;
    for entry in entries {
        let entry = entry.map_err(read_error)?;
        let path = entry.path();
        let file_type = entry.file_type().map_err(|source| IntegrityError::Read {
            path: path.clone(),
            source,
        })?;
        // Inspect the payload tree itself, not directories a symlink points
        // outside it (or back into it).
        if file_type.is_dir() {
            collect_unexpected(root, &path, expected, out)?;
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .map_err(|error| IntegrityError::Read {
                path: path.clone(),
                source: std::io::Error::other(error),
            })?;
        let rel = rel.to_string_lossy().replace('\\', "/");
        if !expected.contains(rel.as_str()) {
            out.push(rel);
        }
    }
    Ok(())
}

pub const SURFACE_FILE: &str = "surface.json";

/// The surface the signed package ships: its compiled `surface.json` bytes from
/// the payload, only when they hash to the blob the signed collection names.
/// `None` for a package that ships none, one whose surface changed after
/// install, or one without a signed record.
#[must_use]
pub fn signed_surface(package: &InstalledPackage) -> Option<Vec<u8>> {
    signed_files(package, &[SURFACE_FILE]).ok()?.pop()?
}

/// The bytes of each of `files` (paths in the payload) the signed package ships, each only when
/// it hashes to the blob the signed collection names: `None` for a file the package does not
/// ship, or one that changed after install.
///
/// # Errors
/// The package's record is missing or broken ([`read_record`]).
pub fn signed_files(
    package: &InstalledPackage,
    files: &[&str],
) -> Result<Vec<Option<Vec<u8>>>, IntegrityError> {
    let record = read_record(&record_dir(package), &package.id, &package.package_id_hex)?;
    Ok(files
        .iter()
        .map(|file| {
            let signed = record.collection.entries.get(*file)?;
            let bytes = std::fs::read(package.payload_root.join(file)).ok()?;
            (BlobHash::of(&bytes) == *signed).then_some(bytes)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use ed25519_dalek::{Signer, SigningKey};

    use super::*;

    fn fixture(root: &Path) -> InstalledPackage {
        fixture_with_collection(
            root,
            &Collection::from_entries([
                ("bin/app".to_string(), BlobHash::of(b"binary bytes")),
                ("data.txt".to_string(), BlobHash::of(b"hello")),
            ]),
        )
    }

    fn fixture_with_collection(root: &Path, collection: &Collection) -> InstalledPackage {
        let manifest_bytes = b"[package]\nid = \"so.tilo.example\"\n".to_vec();
        let collection_bytes = collection.encode();
        let signing_key = SigningKey::from_bytes(&[7_u8; 32]);
        let mut signed = SignedRoot::unsigned(
            BlobHash::of(&manifest_bytes),
            BlobHash::of(&collection_bytes),
            signing_key.verifying_key().to_bytes(),
        );
        signed.signature = Some([0; 64]);
        signed.signature = Some(signing_key.sign(&signed.signing_bytes()).to_bytes());
        let signed_bytes = signed.encode().to_vec();
        let id_hex = BlobHash::of(&signed_bytes).to_hex();

        let payload = root.join("pkgs").join(&id_hex);
        std::fs::create_dir_all(payload.join("bin")).unwrap();
        std::fs::write(payload.join("bin/app"), b"binary bytes").unwrap();
        std::fs::write(payload.join("data.txt"), b"hello").unwrap();
        let meta = root.join("pkgs").join(format!("{id_hex}.pkg"));
        std::fs::create_dir_all(&meta).unwrap();
        std::fs::write(meta.join(SIGNED_ROOT_FILE), &signed_bytes).unwrap();
        std::fs::write(meta.join(MANIFEST_FILE), &manifest_bytes).unwrap();
        std::fs::write(meta.join(COLLECTION_FILE), &collection_bytes).unwrap();
        InstalledPackage {
            id: "so.tilo.example".into(),
            version: "1.0.0".into(),
            package_id_hex: id_hex,
            payload_root: payload,
            manifest_path: meta.join(MANIFEST_FILE),
            publisher_key_hex: String::new(),
            pinned: false,
            installed_at: 0,
            last_used: 0,
            attested_by: String::new(),
            cli_commands: Vec::new(),
            runtime: String::new(),
            source: String::new(),
            held: false,
            payload_bytes: 0,
            system: false,
        }
    }

    /// The record in `meta` with `root` as its signed root, read under the package id those
    /// bytes have: only the signature can then refuse it.
    fn read_with_root(meta: &Path, root: &SignedRoot) -> Result<Record, IntegrityError> {
        let bytes = root.encode().to_vec();
        std::fs::write(meta.join(SIGNED_ROOT_FILE), &bytes).unwrap();
        read_record(meta, "so.tilo.example", &BlobHash::of(&bytes).to_hex())
    }

    #[test]
    fn a_root_its_signature_does_not_cover_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let package = fixture(tmp.path());
        let meta = package.manifest_path.parent().unwrap().to_path_buf();
        let signed =
            SignedRoot::decode(&std::fs::read(meta.join(SIGNED_ROOT_FILE)).unwrap()).unwrap();
        assert!(
            read_with_root(&meta, &signed).is_ok(),
            "the signed record reads"
        );

        let mut tampered = signed.clone();
        tampered.signature.as_mut().unwrap()[0] ^= 1;
        assert!(
            matches!(
                read_with_root(&meta, &tampered),
                Err(IntegrityError::RootSignatureMismatch)
            ),
            "a changed signature is refused"
        );

        // Signed while the root still said it carried none: the bytes it covers are not the
        // ones the record keeps, whose root says it is signed.
        let key = SigningKey::from_bytes(&[7_u8; 32]);
        let mut unsealed = SignedRoot::unsigned(
            signed.manifest_hash,
            signed.payload_root_hash,
            signed.publisher_identity,
        );
        unsealed.signature = Some(key.sign(&unsealed.signing_bytes()).to_bytes());
        assert!(
            matches!(
                read_with_root(&meta, &unsealed),
                Err(IntegrityError::RootSignatureMismatch)
            ),
            "a signature over the unsigned root's bytes is refused"
        );
    }

    tilo_test_env::scenario! {
        fn payload_integrity_is_verified;

        phase verification_requires_an_observable_payload_tree_even_without_files;
        {
            let tmp = tempfile::tempdir().unwrap();
            let package = fixture_with_collection(tmp.path(), &Collection::from_entries([]));
            std::fs::remove_dir_all(&package.payload_root).unwrap();
            let error = verify(&package, &package.payload_root).unwrap_err();
            assert!(matches!(error, IntegrityError::Read { path, source }
                if path == package.payload_root && source.kind() == std::io::ErrorKind::NotFound));

            std::fs::write(&package.payload_root, b"not a directory").unwrap();
            assert!(matches!(verify(&package, &package.payload_root),
                Err(IntegrityError::Read { path, .. }) if path == package.payload_root));
        }

        phase verification_names_every_changed_payload_file;
        {
            {
                let tmp = tempfile::tempdir().unwrap();
                let package = fixture(tmp.path());
                let report = verify(&package, &package.payload_root).unwrap();
                assert!(report.is_intact(), "{report:?}");
                assert_eq!(report.files_checked, 2);
                assert!(report.unexpected.is_empty());
            }
            {
                let tmp = tempfile::tempdir().unwrap();
                let package = fixture(tmp.path());
                std::fs::write(package.payload_root.join("bin/app"), b"tampered").unwrap();
                let report = verify(&package, &package.payload_root).unwrap();
                assert_eq!(report.faults, vec![FileFault::Modified("bin/app".into())]);
            }
            {
                let tmp = tempfile::tempdir().unwrap();
                let package = fixture(tmp.path());
                std::fs::remove_file(package.payload_root.join("data.txt")).unwrap();
                std::fs::write(package.payload_root.join("extra.so"), b"?").unwrap();
                let report = verify(&package, &package.payload_root).unwrap();
                assert_eq!(report.faults, vec![FileFault::Missing("data.txt".into())]);
                assert_eq!(report.unexpected, vec!["extra.so".to_string()]);
            }
        }

        phase a_signed_file_is_read_only_as_the_package_signed_it;
        {
            let tmp = tempfile::tempdir().unwrap();
            let package = fixture(tmp.path());
            std::fs::write(package.payload_root.join("unsigned.txt"), b"?").unwrap();
            let read = signed_files(&package, &["data.txt", "unsigned.txt", "absent"]).unwrap();
            assert_eq!(read, vec![Some(b"hello".to_vec()), None, None]);
            std::fs::write(package.payload_root.join("data.txt"), b"changed").unwrap();
            assert_eq!(
                signed_files(&package, &["data.txt"]).unwrap(),
                vec![None],
                "a file changed after install is not the signed one"
            );
        }

        phase the_install_record_itself_is_under_integrity;
        {
            {
                let tmp = tempfile::tempdir().unwrap();
                let mut package = fixture(tmp.path());
                package.package_id_hex = hex::encode([0u8; 32]);
                let err = verify(&package, &package.payload_root.clone())
                    .expect_err("the record does not describe that package id");
                assert!(matches!(err, IntegrityError::RootIdMismatch));
            }
            {
                let tmp = tempfile::tempdir().unwrap();
                let package = fixture(tmp.path());
                let forged =
                    Collection::from_entries([("bin/app".to_string(), BlobHash::of(b"tampered"))]);
                std::fs::write(record_dir(&package).join(COLLECTION_FILE), forged.encode()).unwrap();
                let err =
                    verify(&package, &package.payload_root).expect_err("covered by the signature");
                assert!(matches!(err, IntegrityError::CollectionMismatch));
            }
            {
                let tmp = tempfile::tempdir().unwrap();
                let mut package = fixture(tmp.path());
                let detached = detached_record_dir(tmp.path(), &package.id);
                std::fs::create_dir_all(detached.parent().unwrap()).unwrap();
                std::fs::rename(record_dir(&package), &detached).unwrap();
                let payload = tmp.path().join("payloads/so.tilo.example");
                std::fs::create_dir_all(payload.parent().unwrap()).unwrap();
                std::fs::rename(&package.payload_root, &payload).unwrap();
                std::fs::copy(detached.join(MANIFEST_FILE), payload.join(MANIFEST_FILE)).unwrap();
                package.payload_root = payload.clone();
                package.manifest_path = payload.join(MANIFEST_FILE);
                let report = verify(&package, &payload).unwrap();
                assert!(
                    report.is_intact() && report.unexpected.is_empty(),
                    "{report:?}"
                );
            }
            {
                let tmp = tempfile::tempdir().unwrap();
                let mut package = fixture(tmp.path());
                package.manifest_path = tmp.path().join("elsewhere/manifest.toml");
                let err = verify(&package, &package.payload_root.clone()).expect_err("no record");
                assert!(matches!(err, IntegrityError::NoRecord(_)));
            }
        }
    }
}
