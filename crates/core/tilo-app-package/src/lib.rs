//! `tilo-app-package` — the format of Tilo packages (`.tapp`).

pub mod blobs;
pub mod chunks;
#[cfg(not(target_arch = "wasm32"))]
pub mod compressed;
pub mod continuity_schema;
pub mod desktop;
pub mod id;
pub mod image;
pub mod manifest;
pub mod pack;
pub mod package;
pub mod review;
pub mod search_keywords;
pub mod signed;
pub mod tapp;
pub mod trust;
pub mod unpack;
pub mod validate;
pub mod verify;
pub mod version;
pub mod view;

pub use blobs::{
    BlobFetcher, BlobHash, BlobSink, BlobSource, Collection, CollectionDecodeError, DiscardBlobs,
    HashingReader, OpenBlob, PackageFetcher,
};
pub use id::{Kind, LANGUAGE_PACK_ID_PREFIX, PackageId, ParsePackageIdError, language_pack_locale};
pub use image::{
    ImageError, ImageSpec, TREE_FILE, TreeSpec, image_manifest, seal_image, seal_image_for,
};
pub use manifest::{
    Capabilities, Cli, DEFAULT_PLATFORMS, DevBuild, Entrypoint, EntrypointType, Image, Manifest,
    ManifestParseError, NetMode, Package, Platform, Providers, Publisher, Requirement, Sandbox,
    SandboxNet, ServiceReq, ServiceReqParseError, SplashSegment, SplashSegmentError, Target, Trust,
    TrustAttestation, WindowKind, dev_app_id,
};
pub use pack::{
    ExternalSigner, PackError, Packed, SigningIdentity, pack, pack_dev, sign_placeholder_root,
};
pub use package::{MetaError, PackageMeta, PinnedImport, import_path, is_safe_path};
pub use signed::{SIGNED_ROOT_LEN, SIGNING_PREFIX_LEN, SignedRoot, SignedRootError};
pub use tapp::{TAPP_FORMAT_VERSION, Tapp, TappError};
pub use trust::{
    ATTESTATION_DOMAIN, AttestorScope, RevocationList, RevokedKey, TrustFile, TrustLoadError,
    TrustedAttestor, TrustedAttestors, attestation_preimage,
};
pub use unpack::{
    UnpackError, unpack, validate_materialized_payload, validate_materialized_payload_within,
};
pub use validate::{
    FORMAT_PROVIDER_MODULE, MODEL_MODULE, ManifestError, validate_manifest,
    validate_manifest_with_payload,
};
pub use verify::{
    SIGNATURE_REFUSAL_KEY, UNSIGNED_REFUSAL_KEY, Verification, root_signature_is_own,
    signature_is_own, verify, verify_with_trust,
};

/// The application size ceiling, in bytes. It lives in a plain file beside
/// this crate so the packaging scripts (`os/scripts/pack-apps.sh`,
/// `dist/apps/package-apps.sh`) read the very same number instead of carrying
/// a copy that can drift.
const APP_SIZE_LIMIT_BYTES: u64 = parse_size_limit(include_str!("../max-app-bytes"));

const fn parse_size_limit(text: &str) -> u64 {
    let mut rest = text.as_bytes();
    let mut value: u64 = 0;
    while let [digit @ b'0'..=b'9', tail @ ..] = rest {
        value = value
            .saturating_mul(10)
            .saturating_add(digit.wrapping_sub(b'0') as u64);
        rest = tail;
    }
    assert!(
        matches!(rest, [] | [b'\n']),
        "max-app-bytes must be a decimal byte count"
    );
    assert!(value > 0, "max-app-bytes must be positive");
    value
}

/// Maximum wire size of an application `.tapp`. Large shared dependencies
/// belong in a versioned runtime bundle; user documents and downloadable
/// content are resources, not application payload.
pub const MAX_APP_TAPP_BYTES: u64 = APP_SIZE_LIMIT_BYTES;

/// Materialized application payload budget. Collection entries may legally
/// share one content-addressed blob; count every reference so deduplication
/// cannot turn a tiny tapp into an arbitrarily large install.
pub const MAX_APP_UNPACKED_BYTES: u64 = APP_SIZE_LIMIT_BYTES;

/// Wire size limit of a Linux, Windows, macOS or Android build. Those systems ship no Tilo
/// toolkit, so the executable links it in; the limit is a distribution
/// policy, not a design target.
pub const MAX_DESKTOP_APP_TAPP_BYTES: u64 = 64 * 1024 * 1024;

/// Bound filesystem work/inodes independently of bytes. Empty files are not
/// allowed to bypass the materialized-byte limit indefinitely.
pub const MAX_APP_PAYLOAD_ENTRIES: usize = 4096;

/// Distinct payload bytes a `kind = "runtime"` package may reference. Runtime
/// bundles are shared by every app built against them, so they travel thin,
/// their payload hosted as chunked objects (see [`chunks`]).
pub const MAX_RUNTIME_PAYLOAD_BYTES: u64 = 1024 * 1024 * 1024;

/// Distinct payload bytes a `kind = "language-pack"` package may reference:
/// one language's catalogues for every app, text.
pub const MAX_LANGUAGE_PACK_PAYLOAD_BYTES: u64 = 16 * 1024 * 1024;

/// The ceiling on the distinct payload bytes the package `manifest`
/// describes may reference: its [`app_size_limit`] for an application,
/// [`MAX_RUNTIME_PAYLOAD_BYTES`] for a runtime, `None` for other kinds.
pub fn payload_size_limit(manifest: &Manifest) -> Option<u64> {
    if manifest.package.kind == Kind::Runtime {
        return Some(MAX_RUNTIME_PAYLOAD_BYTES);
    }
    if manifest.package.kind == Kind::LanguagePack {
        return Some(MAX_LANGUAGE_PACK_PAYLOAD_BYTES);
    }
    app_size_limit(manifest)
}

/// Whether a package of `kind` and wire `size` satisfies the thin-app limit.
pub fn tapp_size_allowed(kind: Kind, size: u64) -> bool {
    kind != Kind::App || size <= MAX_APP_TAPP_BYTES
}

/// The wire and materialized size limit of an application built for the
/// registry `platform` (`registry_types::TILO_OS_PLATFORM`, `"linux"`,
/// `"android"`, …): [`MAX_DESKTOP_APP_TAPP_BYTES`] for a build that links the
/// toolkit in, [`MAX_APP_TAPP_BYTES`] otherwise. The registry enforces it and
/// `tilolang package` reports against it.
#[must_use]
pub fn platform_size_limit(platform: &str) -> u64 {
    if registry_types::DESKTOP_PLATFORMS.contains(&platform) {
        MAX_DESKTOP_APP_TAPP_BYTES
    } else {
        MAX_APP_TAPP_BYTES
    }
}

/// The wire and materialized size limit of the application `manifest`
/// describes: its `[target]` platform's [`platform_size_limit`], or the
/// thin-app limit without one. `None` for non-app bundles.
pub fn app_size_limit(manifest: &Manifest) -> Option<u64> {
    if manifest.package.kind != Kind::App {
        return None;
    }
    // A development build is never published: it installs only on the device that built it, under
    // the local-build ceiling.
    if manifest.package.dev.is_some() {
        return Some(MAX_DESKTOP_APP_TAPP_BYTES);
    }
    Some(
        manifest
            .target
            .as_ref()
            .map_or(MAX_APP_TAPP_BYTES, |target| {
                platform_size_limit(&target.platform)
            }),
    )
}

/// The wire and materialized size limit of an application package a
/// developer session built and signed itself, to install on its own machine:
/// at least [`MAX_DESKTOP_APP_TAPP_BYTES`], the ceiling of a build that links
/// the toolkit in. Such a build is compiled for build speed, not size, and is
/// never published, so the distribution policy of [`app_size_limit`] does not
/// apply to it; the bound on what one package may materialize still does.
/// `None` for non-app bundles. Only a development store applies it
/// (`package_store::dev_env`); the registry and shipped stores hold every
/// application to [`app_size_limit`].
pub fn local_build_size_limit(manifest: &Manifest) -> Option<u64> {
    app_size_limit(manifest).map(|limit| limit.max(MAX_DESKTOP_APP_TAPP_BYTES))
}

#[cfg(test)]
mod size_tests {
    use super::*;

    tilo_test_env::scenario! {
        fn package_size_limits_follow_the_platform_and_kind;

        phase builds_that_link_the_toolkit_in_get_the_desktop_limit;
        {
            for platform in [
                "linux",
                "windows",
                "macos",
                registry_types::ANDROID_PLATFORM,
            ] {
                assert_eq!(
                    platform_size_limit(platform),
                    MAX_DESKTOP_APP_TAPP_BYTES,
                    "{platform}"
                );
            }
            for platform in [registry_types::TILO_OS_PLATFORM, "web", "unknown"] {
                assert_eq!(
                    platform_size_limit(platform),
                    MAX_APP_TAPP_BYTES,
                    "{platform}"
                );
            }
        }

        phase runtime_bundles_are_not_held_to_the_app_limit;
        {
            assert!(tapp_size_allowed(Kind::App, MAX_APP_TAPP_BYTES));
            assert!(!tapp_size_allowed(Kind::App, MAX_APP_TAPP_BYTES + 1));
            assert!(tapp_size_allowed(Kind::Runtime, u64::MAX));
        }
    }
}
