//! Where a device's runtime bundles live, and which of them a launch may run a program under:
//! the same answer on every platform the daemon runs on, though only Linux's launcher turns it
//! into a sandbox.

use std::path::{Path, PathBuf};

/// Why a bundle a device keeps is not one a launch may run a program under.
#[derive(Debug)]
pub enum TrustError {
    /// The bundle carries no signature at all.
    Unsigned,
    /// It is signed, but does not verify, or by no publisher the system lists.
    Refused(String),
}

impl std::fmt::Display for TrustError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsigned => f.write_str("it is unsigned"),
            Self::Refused(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for TrustError {}

/// What a launch requires of a runtime bundle beyond the trust list: the publisher a manifest
/// names, and whether an unsigned bundle may stand in.
#[derive(Clone, Debug, Default)]
pub struct Policy {
    pub require_publisher: Option<String>,
    pub allow_unsigned: bool,
}

/// The version `raw` (`<name>/<version>`) names and the places a launch looks for it, in the
/// order it looks. `None` when `raw` is malformed or names a version that is not one path
/// component.
#[must_use]
pub fn candidates(raw: &str) -> Option<(String, Vec<PathBuf>)> {
    let (_, named) = raw
        .split_once('/')
        .filter(|(name, version)| !name.is_empty() && valid_version(version))?;
    // A package built against no exact build names a release: it runs on this device's build
    // of it ([`runtime_bundle::installed_build`]).
    let roots: Vec<PathBuf> = user_root()
        .into_iter()
        .chain([runtime_bundle::system_bundle_path("")])
        .collect();
    let version =
        runtime_bundle::installed_build(named, &roots).unwrap_or_else(|| named.to_owned());
    let per_user = runtime_bundle::default_bundle_path_from(
        package_store::dev_env::dev_override(runtime_bundle::RUNTIME_DIR_ENV),
        &version,
    )
    .ok();
    let system = runtime_bundle::system_bundle_path(&version);
    let ranked = ranked(&version, per_user, system);
    Some((version, ranked))
}

/// Where a launch looks for `version`, in the order it looks: an ABI-bound version names its
/// payload, so the image's bundle is the same bytes and comes first; a release-only version is
/// the person's own install's, and stands in for the image's.
pub(crate) fn ranked(version: &str, per_user: Option<PathBuf>, system: PathBuf) -> Vec<PathBuf> {
    if runtime_bundle::split_abi_version(version).is_some() {
        [system].into_iter().chain(per_user).collect()
    } else {
        per_user.into_iter().chain([system]).collect()
    }
}

/// A version is one plain path component under the runtime roots and `/run/tilo-runtime`.
pub(crate) fn valid_version(version: &str) -> bool {
    !version.is_empty()
        && version.len() <= 64
        && version != "."
        && version != ".."
        && version
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'+' | b'_'))
}

/// The bundle a launch runs for the runtime `raw` (`tilolang/<version>`): the first place it
/// looks that holds one. `None` when it is installed nowhere a launch looks, or `raw` is
/// malformed.
#[must_use]
pub fn bundle_dir(raw: &str) -> Option<PathBuf> {
    candidates(raw)?
        .1
        .into_iter()
        .find(|cand| cand.join(runtime_bundle::BUNDLE_MANIFEST_FILENAME).exists())
}

/// Whether the runtime `raw` names is installed where a launch looks for it.
#[must_use]
pub fn installed(raw: &str) -> bool {
    bundle_dir(raw).is_some()
}

/// The directory this person's runtime bundles are installed in, or `None` when the machine
/// names no data directory.
#[must_use]
pub fn user_root() -> Option<PathBuf> {
    runtime_bundle::bundle_root_from(package_store::dev_env::dev_override(
        runtime_bundle::RUNTIME_DIR_ENV,
    ))
    .ok()
}

/// The runtime bundle at `path` as one a program this device attests may run under: proven whole
/// as a launch proves it (the image's as a root-owned tree, the device store's byte by byte), and
/// signed by a runtime publisher the system lists. Never a bundle any key signed where nothing is
/// listed, nor one an app brings signed by its own publisher.
///
/// # Errors
/// The bundle does not verify, or no runtime publisher the system lists signed it.
pub fn listed_bundle(path: &Path) -> Result<runtime_bundle::BundleManifest, TrustError> {
    let system = path.starts_with(runtime_bundle::system_bundle_path(""));
    let manifest = verified_bundle(path, &Policy::default(), system)?;
    let refused = |reason: String| TrustError::Refused(reason);
    let trusted =
        load_trusted_publishers_for_bundle(path).map_err(|error| refused(error.to_string()))?;
    if manifest
        .publisher_hex
        .as_deref()
        .is_some_and(|publisher| trusted.lists(publisher))
    {
        Ok(manifest)
    } else {
        Err(refused(
            "it is signed by no runtime publisher this system lists".to_owned(),
        ))
    }
}

/// The bundle at `path` verified whole as a launch proves it (the image's as a root-owned tree,
/// the device store's byte by byte), and against the trust list plus what `policy` names.
///
/// # Errors
/// The bundle does not verify, is unsigned where `policy` requires a signature, or no runtime
/// publisher the system lists signed it.
pub fn verified_bundle(
    path: &Path,
    policy: &Policy,
    system_bundle: bool,
) -> Result<runtime_bundle::BundleManifest, TrustError> {
    let refused = |reason: String| TrustError::Refused(reason);
    let trusted =
        load_trusted_publishers_for_bundle(path).map_err(|error| refused(error.to_string()))?;
    let verify_opts = runtime_bundle::VerifyOptions {
        require_publisher: policy.require_publisher.clone(),
        require_signature: !policy.allow_unsigned,
        require_arch: None,
    };
    let verified = if system_bundle {
        runtime_bundle::verify_bundle_metadata_with(path, &verify_opts).and_then(|manifest| {
            if system_bundle_tree_is_root_owned(path, &manifest) {
                Ok(manifest)
            } else {
                Err(runtime_bundle::BundleError::Io(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "system runtime is not an immutable root-owned tree",
                )))
            }
        })
    } else {
        // A per-user bundle is writable by unconfined processes, so every byte is proven before it is
        // used.
        let records = runtime_bundle::record::directory();
        runtime_bundle::verify_bundle_recorded_with(path, &verify_opts, records.as_deref()).map(
            |(manifest, check)| {
                tracing::debug!(
                    bundle = %path.display(),
                    by_verity = check.by_verity,
                    by_record = check.by_record,
                    hashed = check.hashed,
                    hashed_bytes = check.hashed_bytes,
                    "per-user runtime verified"
                );
                manifest
            },
        )
    };
    match verified {
        Ok(manifest) => {
            trusted
                .check(&manifest)
                .map_err(|error| refused(error.to_string()))?;
            Ok(manifest)
        }
        Err(runtime_bundle::BundleError::NotSigned) => Err(TrustError::Unsigned),
        Err(e) => Err(refused(e.to_string())),
    }
}

/// A single-entry trust list is the pin handed to `verify_bundle_with`; longer lists are checked after
/// it returns.
fn load_trusted_publishers_for_bundle(
    bundle: &Path,
) -> std::io::Result<runtime_bundle::component_pins::BundleTrust> {
    let path = trusted_publishers_path_from(package_store::dev_env::dev_override(
        crate::dev_env::TRUSTED_PUBLISHERS_FILE_ENV,
    ));
    runtime_bundle::component_pins::load_for_bundle(&path, bundle)
}

/// Where the trusted-publisher list is read from, given the override the build's check let through.
fn trusted_publishers_path_from(allowed_override: Option<std::ffi::OsString>) -> PathBuf {
    allowed_override.map_or_else(tilo_paths::runtime_publishers, PathBuf::from)
}

#[cfg(unix)]
pub(crate) fn system_bundle_tree_is_root_owned(
    root: &Path,
    manifest: &runtime_bundle::BundleManifest,
) -> bool {
    fn secure(path: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let Ok(metadata) = std::fs::symlink_metadata(path) else {
            return false;
        };
        !metadata.file_type().is_symlink() && metadata.uid() == 0 && metadata.mode() & 0o022 == 0
    }

    let Ok(root) = root.canonicalize() else {
        return false;
    };

    // A writable ancestor could replace the version directory, so every signed file and its parents
    // are checked.
    let mut ancestor = Some(root.as_path());
    while let Some(path) = ancestor {
        if !secure(path) {
            return false;
        }
        ancestor = path.parent();
    }
    if !secure(&root.join(runtime_bundle::BUNDLE_MANIFEST_FILENAME)) {
        return false;
    }
    for file in &manifest.files {
        let path = root.join(&file.path);
        if !secure(&path) {
            return false;
        }
        let mut parent = path.parent();
        while let Some(dir) =
            parent.filter(|dir| dir.starts_with(root.as_path()) && *dir != root.as_path())
        {
            if !secure(dir) {
                return false;
            }
            parent = dir.parent();
        }
    }
    true
}

#[cfg(not(unix))]
pub(crate) fn system_bundle_tree_is_root_owned(
    _root: &Path,
    _manifest: &runtime_bundle::BundleManifest,
) -> bool {
    false
}

#[cfg(test)]
mod runtime_candidate_tests {
    use super::*;

    #[test]
    fn an_abi_bound_runtime_runs_on_the_system_copy_of_its_identity() {
        let user = PathBuf::from("/home/ana/.local/share/tilo-runtime");
        let system = PathBuf::from("/usr/lib/tilo-runtime");
        let bound = "2026.07+native.0123456789abcdef0123456789abcdef";
        assert_eq!(
            ranked(bound, Some(user.join(bound)), system.join(bound)),
            [system.join(bound), user.join(bound)],
            "the version names its payload, so the system's bundle is the same bytes"
        );
        // A release-only version names no payload: the person's own install stands in for the
        // system's.
        assert_eq!(
            ranked("1", Some(user.join("1")), system.join("1")),
            [user.join("1"), system.join("1")]
        );
        assert_eq!(
            ranked(bound, None, system.join(bound)),
            [system.join(bound)]
        );
    }
}

#[cfg(test)]
mod dev_override_tests {
    use super::*;
    use crate::dev_env::TRUSTED_PUBLISHERS_FILE_ENV;
    use package_store::dev_env::dev_override_from;

    #[test]
    fn trust_roots_follow_the_build_profile() {
        {
            let path = trusted_publishers_path_from(dev_override_from(
                false,
                TRUSTED_PUBLISHERS_FILE_ENV,
                Some("/tmp/attacker-publishers.txt".into()),
            ));
            assert_eq!(path, tilo_paths::runtime_publishers());
        }
        {
            let path = trusted_publishers_path_from(dev_override_from(
                true,
                TRUSTED_PUBLISHERS_FILE_ENV,
                Some("/dev/runtime/trusted-publishers.txt".into()),
            ));
            assert_eq!(path, Path::new("/dev/runtime/trusted-publishers.txt"));
        }
        {
            let guarded = dev_override_from(
                false,
                runtime_bundle::RUNTIME_DIR_ENV,
                Some("/tmp/attacker-runtime".into()),
            );
            // Resolution may fail with no data dir; it must never land under the override.
            if let Ok(path) = runtime_bundle::default_bundle_path_from(guarded, "1") {
                assert!(!path.starts_with("/tmp/attacker-runtime"), "{path:?}");
            }
            let honoured = dev_override_from(
                true,
                runtime_bundle::RUNTIME_DIR_ENV,
                Some("/dev/runtime".into()),
            );
            assert_eq!(
                runtime_bundle::default_bundle_path_from(honoured, "1").ok(),
                Some(PathBuf::from("/dev/runtime/1"))
            );
        }
    }
}
