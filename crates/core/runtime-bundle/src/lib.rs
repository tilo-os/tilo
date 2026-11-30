//! Tilo runtime bundle producer and verifier.
//!
//! A bundle is a directory (`bundle.toml`, `lib/`, optional `etc/ld.so.cache`) holding a host-copied
//! loader and libc. It is content-addressed: `bundle.toml.root_hash` is a BLAKE3 root over the sorted
//! `(path, blake3(file))` pairs, so any byte change flips it.
//!
//! The source paths are architecture-specific ([`host_minimal_paths_for`]) and each is probed against
//! the host, since Debian and Fedora layouts differ and only what exists is copied.

pub mod component_pins;
pub mod gc;
pub mod record;
pub mod verity;

pub use record::VerificationRecord;

use getrandom::{SysRng, rand_core::UnwrapErr};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use tilo_clock::unix_now;

use serde::{Deserialize, Serialize};
use tilo_files::native::checked::Identity as FileIdentity;

/// Standard bundle manifest filename inside a bundle directory.
pub const BUNDLE_MANIFEST_FILENAME: &str = "bundle.toml";

/// Domain-separation prefix for the bundle-signing preimage; bumped only on a wire-breaking change.
pub const BUNDLE_SIGNING_DOMAIN: &[u8] = b"tilo-runtime-bundle-v1\0";

/// Domain-separation prefix for the preimage of a bundle's fs-verity
/// signature ([`BundleManifest::verity_signature_hex`]).
pub const VERITY_SIGNING_DOMAIN: &[u8] = b"tilo-runtime-bundle-verity-v1\0";

/// Domain-separation prefix of a runtime build's ABI digest.
pub const ABI_DIGEST_DOMAIN: &[u8] = b"tilo-runtime-abi-v1\0";

/// Separates a runtime release from its ABI digest in a bundle version:
/// `2026.07+native.<32 hex>`. The same spelling `registry_types` parses in
/// an app's `tilo-runtime/<version>`.
pub const NATIVE_ABI_MARKER: &str = "+native.";

pub const ABI_DIGEST_HEX_LEN: usize = 32;

/// The ABI digest of the runtime build whose payload has `root_hash`.
///
/// Thin apps link the bundle's Rust dylibs (`libruntime_dylib.so`,
/// `libstd-<hash>.so`), which have no stable ABI: an app runs only on the
/// exact build it was linked against. The digest covers every payload byte,
/// so two bundles share it exactly when an app linked against one loads the
/// other.
#[must_use]
pub fn abi_digest(root_hash: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(ABI_DIGEST_DOMAIN);
    hasher.update(root_hash.as_bytes());
    let mut hex = hasher.finalize().to_hex().to_string();
    hex.truncate(ABI_DIGEST_HEX_LEN);
    hex
}

/// The bundle version of the build of `release` whose payload has
/// `root_hash`: `<release>+native.<abi digest>`.
#[must_use]
pub fn abi_version(release: &str, root_hash: &str) -> String {
    format!("{release}{NATIVE_ABI_MARKER}{}", abi_digest(root_hash))
}

/// Split an ABI-bound bundle version into its release and digest; `None`
/// for a version that names a release only (an engine runtime, a
/// development bundle).
#[must_use]
pub fn split_abi_version(version: &str) -> Option<(&str, &str)> {
    version.split_once(NATIVE_ABI_MARKER)
}

/// How many hex digits of a Tilo runtime build's ABI digest a language runtime linked against it
/// names ([`linked_for`]): enough to tell builds apart, short enough that the version stays one
/// path component of the length a runtime version may be.
pub const LINKED_BUILD_HEX_LEN: usize = 16;

/// The language runtime `language` (`<name>/<release>+<flavor>.<key>`, the tilolang runtime
/// `tilolang/0.1.0+tilolang.<std digest>`) as built against the Tilo runtime `tilo`. Its binary is
/// thin: it links the Tilo runtime's Rust dylibs, which have no stable ABI, so it runs on that
/// exact build alone, and its version names the build (`<…>.<first 16 of tilo's ABI digest>`).
/// Built against no exact build (`tilo` names a release), it is `language` as it is.
#[must_use]
pub fn linked_for(language: &str, tilo: &str) -> String {
    match tilo
        .split_once('/')
        .and_then(|(_, version)| split_abi_version(version))
    {
        Some((_, digest)) => match digest.get(..LINKED_BUILD_HEX_LEN) {
            Some(build) => format!("{language}.{build}"),
            None => language.to_owned(),
        },
        None => language.to_owned(),
    }
}

/// The Tilo runtime build the language runtime `runtime` was linked against, by the start of its
/// ABI digest ([`linked_for`]); `None` for one that names no build.
#[must_use]
pub fn linked_build(runtime: &str) -> Option<&str> {
    let (_, flavor) = runtime.split_once('/')?.1.split_once('+')?;
    let mut parts = flavor.split('.');
    let (_name, _key, build) = (parts.next()?, parts.next()?, parts.next()?);
    (parts.next().is_none()
        && build.len() == LINKED_BUILD_HEX_LEN
        && build
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)))
    .then_some(build)
}

/// Why the language runtime `language`, whose binary links the Tilo runtime's libraries, cannot
/// run on the Tilo runtime `tilo`: it was linked against another build, or names none while `tilo`
/// is an exact build. Its binary would fail to load the libraries, or load ones whose symbols are
/// not the ones it was linked against. `None` when they pair, or when `tilo` names a release only
/// (a development runtime).
#[must_use]
pub fn link_refusal(language: &str, tilo: &str) -> Option<String> {
    let (_, digest) = tilo
        .split_once('/')
        .and_then(|(_, version)| split_abi_version(version))?;
    match linked_build(language) {
        Some(build) if digest.starts_with(build) => None,
        Some(build) => Some(format!(
            "the runtime {language} was built against another Tilo runtime build ({build}…) \
             than {tilo}, whose libraries it links: update the app, which brings the pair it was \
             built with"
        )),
        None => Some(format!(
            "the runtime {language} names no Tilo runtime build it was linked against, so it \
             cannot be known to load {tilo}'s libraries: update the app, which brings the pair it \
             was built with"
        )),
    }
}

/// Bundle metadata written into `bundle.toml`; fields are stable so `verify` roundtrips across tool versions.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleManifest {
    /// Human-readable version tag — matches `tilo-runtime/<version>` in a package manifest.
    pub version: String,
    /// Target architecture the bundle was built for (matches
    /// `std::env::consts::ARCH`); a launcher on the wrong arch refuses
    /// the bundle rather than getting the loader wrong at exec time. A
    /// bundle of universal macOS binaries names each architecture they
    /// hold, joined by `+` (`aarch64+x86_64`): see [`BundleManifest::runs_on`].
    pub arch: String,
    /// BLAKE3 root hash over the sorted (path, file-hash) list; hex, lowercase, 64 chars.
    pub root_hash: String,
    /// Sorted list of every bundle file (relative to root) with its BLAKE3, sorted for deterministic encoding.
    #[serde(default)]
    pub files: Vec<BundleFile>,
    /// Produced-at unix time; informational only — the hash is what matters for identity.
    #[serde(default)]
    pub produced_at: u64,
    /// Optional publisher Ed25519 public key, hex-encoded (64 chars); present iff signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub publisher_hex: Option<String>,
    /// Optional Ed25519 signature over `blake3(DOMAIN || version || root_hash)`, hex-encoded (128 chars); present iff signed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signature_hex: Option<String>,
    /// The same publisher's Ed25519 signature over [`verity_signing_preimage`]:
    /// the version, the root hash and every file's [`BundleFile::verity`]
    /// digest. A separate signature, so the root hash, the runtime's ABI
    /// digest and the signature older launchers check are unchanged by it.
    /// Absent on unsigned bundles and on bundles built before fs-verity.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verity_signature_hex: Option<String>,
}

impl BundleManifest {
    /// Whether the bundle holds code for `arch`: its one architecture, or one of a universal
    /// bundle's.
    #[must_use]
    pub fn runs_on(&self, arch: &str) -> bool {
        self.arch.split('+').any(|held| held == arch)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleFile {
    /// Path relative to the bundle root, always `/`-separated for portable encoding.
    pub path: String,
    /// BLAKE3 hash of the file bytes. Hex, lowercase.
    pub hash: String,
    pub size: u64,
    /// The file's fs-verity digest (SHA-256, 4 KiB blocks, no salt; see [`enable_bundle_verity`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verity: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum BundleError {
    #[error("i/o: {0}")]
    Io(#[from] std::io::Error),
    #[error("no bundle sources found — checked {checked:?}")]
    NoSources { checked: Vec<PathBuf> },
    #[error("bundle root {root} contains no lib/ payload")]
    EmptyBundle { root: PathBuf },
    #[error("bundle.toml not found at {path}")]
    ManifestMissing { path: PathBuf },
    #[error("bundle.toml parse error: {0}")]
    ManifestParse(String),
    #[error("hash mismatch: expected {expected} in bundle.toml, computed {computed}")]
    HashMismatch { expected: String, computed: String },
    #[error("file listed in bundle.toml is missing from the payload: {path}")]
    FileMissing { path: String },
    #[error("file present in payload but not listed in bundle.toml: {path}")]
    FileUnlisted { path: String },
    #[error("invalid payload path in bundle.toml: {path}")]
    InvalidPayloadPath { path: String },
    #[error("payload entry is not a regular file: {path}")]
    NonRegularFile { path: String },
    #[error("file size mismatch for {path}: expected {expected}, got {actual}")]
    SizeMismatch {
        path: String,
        expected: u64,
        actual: u64,
    },
    #[error("no device store — set TILO_APPS_DATA_DIR, or XDG_DATA_HOME / HOME")]
    NoDataDir,
    #[error("SOURCE_DATE_EPOCH must be an unsigned unix timestamp: {0}")]
    InvalidSourceDateEpoch(String),
    #[error("bundle is not signed — signature required (pass --allow-unsigned-runtime to opt out)")]
    NotSigned,
    #[error("bundle signature does not verify against embedded publisher")]
    BadSignature,
    #[error("bundle fs-verity signature does not verify against embedded publisher")]
    BadVeritySignature,
    #[error("bundle publisher {actual} does not match required {required}")]
    PublisherMismatch { required: String, actual: String },
    #[error("bundle arch {actual:?} does not match host arch {host:?}")]
    ArchMismatch { actual: String, host: String },
    // Named trailing argument: thiserror 2 rejects mixing `{0}` (tuple
    // field) with a bare `{}` in one format string.
    #[error("no host source table for arch {0} — supported: {supported}", supported = supported_archs().join(", "))]
    UnsupportedArch(String),
    #[error("identity file: {0}")]
    IdentityIo(String),
    #[error("identity file: {0}")]
    IdentityParse(String),
    #[error("bundle signature field {field} is malformed: {reason}")]
    SignatureFieldMalformed { field: &'static str, reason: String },
    #[error("extra lib to include is missing from the host: {path}")]
    IncludeMissing { path: PathBuf },
    #[error("extra lib to include has no file name: {path}")]
    IncludeUnnamed { path: PathBuf },
    #[error("included directory holds something other than files and directories: {path}")]
    IncludeSpecialFile { path: PathBuf },
    #[error(
        "included binary must be a bounded regular native executable or Windows library with a fixed basename: {path}"
    )]
    IncludeInvalidBinary { path: PathBuf },
    #[error("included binary is {bytes} bytes, over the {limit} a bundle takes: {path}")]
    IncludeBinaryTooLarge {
        path: PathBuf,
        bytes: u64,
        limit: u64,
    },
    #[error("different included binaries claim the same basename: {name}")]
    IncludeDuplicateBinary { name: String },
    #[error(
        "{name} is named twice with different bytes, {first} and {second}: a bundle signs one \
         library per soname"
    )]
    IncludeConflict {
        name: String,
        first: PathBuf,
        second: PathBuf,
    },
    #[error(
        "bundle version {version} claims ABI digest {claimed}, but its payload's digest is \
         {computed}: it is not the runtime build it names"
    )]
    AbiDigestMismatch {
        version: String,
        claimed: String,
        computed: String,
    },
    #[error("runtime release {0:?} must not be empty or contain `/` or `+`")]
    InvalidRelease(String),
}

/// The set of host source paths for a given target architecture.
///
/// Absolute paths on the *host*, resolved against `--from` (default
/// `/`); missing ones are silently skipped, so the result is still
/// hash-stable since the manifest lists only what was actually
/// included. Two layouts are covered per arch: Fedora/RHEL-ish
/// (`/lib64`, `/usr/lib64`) and Debian/Ubuntu-ish
/// (`/lib/<arch>-linux-gnu`). Adding an architecture means adding a
/// row here and to `CANONICAL_LOADER_PATHS` on the sandbox side.
pub fn host_minimal_paths_for(arch: &str) -> Option<&'static [&'static str]> {
    match arch {
        "x86_64" => Some(HOST_MINIMAL_PATHS_X86_64),
        "aarch64" => Some(HOST_MINIMAL_PATHS_AARCH64),
        _ => None,
    }
}

pub fn supported_archs() -> Vec<&'static str> {
    vec!["x86_64", "aarch64"]
}

/// The files a bundle for `arch` takes from the host root `from` that are there: each one's path
/// on a host, and where it is under `from`. Whoever cannot hand a builder the whole root (the
/// device daemon cannot read a caller's files) hands it these, laid out as a root of their own.
///
/// # Errors
///
/// [`BundleError::UnsupportedArch`] for an architecture no bundle is built for.
pub fn host_root_files(
    from: &Path,
    arch: &str,
) -> Result<Vec<(&'static str, PathBuf)>, BundleError> {
    let paths = host_minimal_paths_for(arch)
        .ok_or_else(|| BundleError::UnsupportedArch(arch.to_string()))?;
    Ok(paths
        .iter()
        .copied()
        .chain([HOST_LD_SO_CACHE])
        .map(|path| (path, resolve_from(from, path)))
        .filter(|(_, at)| at.exists())
        .collect())
}

/// The host's architecture, the default target.
pub fn host_arch() -> &'static str {
    std::env::consts::ARCH
}

/// `x86_64` loader + libc set: Fedora (/lib64), Debian
/// (/lib/x86_64-linux-gnu via symlink), and legacy /lib/ld-linux.so.2.
pub const HOST_MINIMAL_PATHS_X86_64: &[&str] = &[
    "/lib64/ld-linux-x86-64.so.2",
    "/lib/ld-linux-x86-64.so.2",
    "/lib/ld-linux.so.2",
    "/usr/lib64/ld-linux-x86-64.so.2",
    "/lib/x86_64-linux-gnu/ld-linux-x86-64.so.2",
    "/lib64/libc.so.6",
    "/lib64/libgcc_s.so.1",
    "/lib64/libm.so.6",
    "/lib64/libdl.so.2",
    "/lib64/libpthread.so.0",
    "/lib64/librt.so.1",
    "/lib64/libutil.so.1",
    "/lib/x86_64-linux-gnu/libc.so.6",
    "/lib/x86_64-linux-gnu/libgcc_s.so.1",
    "/lib/x86_64-linux-gnu/libm.so.6",
    "/lib/x86_64-linux-gnu/libdl.so.2",
    "/lib/x86_64-linux-gnu/libpthread.so.0",
    "/lib/x86_64-linux-gnu/librt.so.1",
    "/lib/x86_64-linux-gnu/libutil.so.1",
];

/// aarch64 loader + libc set: Debian (/lib/aarch64-linux-gnu) and Fedora (/lib64, same convention as `x86_64`).
pub const HOST_MINIMAL_PATHS_AARCH64: &[&str] = &[
    "/lib/ld-linux-aarch64.so.1",
    "/lib64/ld-linux-aarch64.so.1",
    "/usr/lib64/ld-linux-aarch64.so.1",
    "/lib/aarch64-linux-gnu/ld-linux-aarch64.so.1",
    // Fedora aarch64's /lib64 is a real dir (not a symlink to
    // /usr/lib64, which also exists) — bundle both.
    "/lib64/libc.so.6",
    "/lib64/libgcc_s.so.1",
    "/lib64/libm.so.6",
    "/lib64/libdl.so.2",
    "/lib64/libpthread.so.0",
    "/lib64/librt.so.1",
    "/lib64/libutil.so.1",
    "/usr/lib64/libc.so.6",
    "/usr/lib64/libgcc_s.so.1",
    "/usr/lib64/libm.so.6",
    "/usr/lib64/libdl.so.2",
    "/usr/lib64/libpthread.so.0",
    "/usr/lib64/librt.so.1",
    "/usr/lib64/libutil.so.1",
    "/lib/aarch64-linux-gnu/libc.so.6",
    "/lib/aarch64-linux-gnu/libgcc_s.so.1",
    "/lib/aarch64-linux-gnu/libm.so.6",
    "/lib/aarch64-linux-gnu/libdl.so.2",
    "/lib/aarch64-linux-gnu/libpthread.so.0",
    "/lib/aarch64-linux-gnu/librt.so.1",
    "/lib/aarch64-linux-gnu/libutil.so.1",
];

/// Optional `/etc/ld.so.cache` — loader falls back to a slower search without it; include when present.
pub const HOST_LD_SO_CACHE: &str = "/etc/ld.so.cache";

/// Environment override naming the root that holds `<version>/` bundle
/// directories instead of the device's own store.
///
/// Repointing `XDG_DATA_HOME` for a session's own documents would
/// also move the device store a session resolves without `TILO_APPS_DATA_DIR`, and with it
/// the runtimes installed there, breaking every app's launch — this variable lets a caller
/// keep the (shared) runtime reachable without moving it into the session's isolated
/// documents.
pub const RUNTIME_DIR_ENV: &str = "TILO_RUNTIME_BUNDLE_DIR";

/// The directory under the device's store ([`tilo_paths::device_data_dir`]) that holds the
/// bundles: `runtimes/<version>/`.
const BUNDLES_IN_STORE: &str = "runtimes";

/// Where the device store at `store` keeps its runtime bundles: `runtimes/` beside its packages.
///
/// A program compiling or verifying against a store it was handed needs this rather than
/// [`bundle_root`], which reads the store of the process it runs in.
#[must_use]
pub fn bundles_in_store(store: &Path) -> PathBuf {
    store.join(BUNDLES_IN_STORE)
}

/// Root holding the bundles, before the version is appended: [`RUNTIME_DIR_ENV`] when set and
/// non-empty, else `runtimes` in the device's own store.
///
/// # Errors
///
/// Returns [`BundleError::NoDataDir`] if [`RUNTIME_DIR_ENV`] is unset and the device's data
/// directory can't be resolved (`TILO_APPS_DATA_DIR`, `XDG_DATA_HOME` and `HOME` unset).
pub fn bundle_root() -> Result<PathBuf, BundleError> {
    bundle_root_from(std::env::var_os(RUNTIME_DIR_ENV))
}

pub fn bundle_root_from(root_override: Option<std::ffi::OsString>) -> Result<PathBuf, BundleError> {
    if let Some(dir) = root_override
        && !dir.is_empty()
    {
        return Ok(PathBuf::from(dir));
    }
    let store = tilo_paths::device_data_dir().ok_or(BundleError::NoDataDir)?;
    Ok(bundles_in_store(&store))
}

/// Default bundle directory: `runtimes/<v>/` in the device's own store
/// ([`tilo_paths::device_data_dir`]), unless [`RUNTIME_DIR_ENV`] names another root.
///
/// # Errors
///
/// Returns [`BundleError::NoDataDir`] under the same condition as [`bundle_root`].
pub fn default_bundle_path(version: &str) -> Result<PathBuf, BundleError> {
    Ok(bundle_root()?.join(version))
}

pub fn default_bundle_path_from(
    root_override: Option<std::ffi::OsString>,
    version: &str,
) -> Result<PathBuf, BundleError> {
    Ok(bundle_root_from(root_override)?.join(version))
}

/// System-wide fallback: `/usr/lib/tilo-runtime/<v>/`.
pub fn system_bundle_path(version: &str) -> PathBuf {
    PathBuf::from("/usr/lib/tilo-runtime").join(version)
}

/// The installed build a launch runs for `version`, the version a package names, looking in
/// `roots` (the directories holding `<version>/bundle.toml`): `version` itself when it is
/// installed. A package built against no exact build names a release instead, the Tilo runtime
/// `2026.07` and the tilolang runtime `0.1.0+tilolang.<key>` it brings: each is this device's
/// build of it, the Tilo runtime a build of that release and the language runtime that release
/// as linked against an installed Tilo runtime build ([`linked_for`]). Of several, the pair
/// installed together is taken, and of those the last by version, so every lookup of a package's
/// runtimes takes the same pair. `None` when no build of `version` is installed.
#[must_use]
pub fn installed_build(version: &str, roots: &[PathBuf]) -> Option<String> {
    let installed: Vec<String> = {
        let mut installed: Vec<String> = roots
            .iter()
            .filter_map(|root| fs::read_dir(root).ok())
            .flatten()
            .flatten()
            .filter(|entry| entry.path().join(BUNDLE_MANIFEST_FILENAME).exists())
            .filter_map(|entry| entry.file_name().into_string().ok())
            .collect();
        installed.sort();
        installed.dedup();
        installed
    };
    if installed.iter().any(|build| build == version) {
        return Some(version.to_owned());
    }
    let is_hex = |text: &str| {
        text.len() == LINKED_BUILD_HEX_LEN
            && text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    };
    // The linked Tilo runtime build each installed language runtime names.
    let linked: Vec<&str> = installed
        .iter()
        .filter_map(|build| build.rsplit_once('.').map(|(_, linked)| linked))
        .filter(|linked| is_hex(linked))
        .collect();
    let digests: Vec<&str> = installed
        .iter()
        .filter_map(|build| split_abi_version(build).map(|(_, digest)| digest))
        .collect();
    let (paired, alone): (Vec<&String>, Vec<&String>) = if version.contains('+') {
        // A language runtime's release: its builds name the Tilo runtime build they link.
        installed
            .iter()
            .filter(|build| {
                build
                    .strip_prefix(version)
                    .and_then(|rest| rest.strip_prefix('.'))
                    .is_some_and(is_hex)
            })
            .partition(|build| {
                build.rsplit_once('.').is_some_and(|(_, linked)| {
                    digests.iter().any(|digest| digest.starts_with(linked))
                })
            })
    } else {
        installed
            .iter()
            .filter(|build| split_abi_version(build).is_some_and(|(release, _)| release == version))
            .partition(|build| {
                split_abi_version(build).is_some_and(|(_, digest)| {
                    linked.iter().any(|linked| digest.starts_with(linked))
                })
            })
    };
    paired
        .last()
        .or_else(|| alone.last())
        .map(|build| (*build).clone())
}

/// The directories a device keeps its runtime bundles in, in the order a launch reads them: its
/// store's ([`bundle_root`]) when it names one, then the image's.
#[must_use]
pub fn bundle_roots() -> Vec<PathBuf> {
    bundle_root()
        .ok()
        .into_iter()
        .chain([system_bundle_path("")])
        .collect()
}

/// Walk the search path and return the first existing bundle dir with a `bundle.toml` (the
/// device's store, then the image's).
pub fn resolve_bundle_path(version: &str) -> Option<PathBuf> {
    // A release a package names is the device's build of it.
    let built = installed_build(version, &bundle_roots());
    let version = built.as_deref().unwrap_or(version);
    if let Ok(p) = default_bundle_path(version)
        && p.join(BUNDLE_MANIFEST_FILENAME).exists()
    {
        return Some(p);
    }
    let sys = system_bundle_path(version);
    if sys.join(BUNDLE_MANIFEST_FILENAME).exists() {
        return Some(sys);
    }
    None
}

/// The content root hash of the files under `dir`, as a bundle's `bundle.toml` records it: each
/// file's path from `dir`, '/'-separated, and its BLAKE3, sorted. What a build stamps its own
/// libraries by, so the build of the runtime an app ships is the build's, never written by hand.
///
/// # Errors
/// A file under `dir` cannot be read, or `dir` cannot be walked.
pub fn tree_root_hash(dir: &Path) -> std::io::Result<String> {
    let mut files: Vec<(String, String)> = Vec::new();
    let mut pending = vec![dir.to_path_buf()];
    while let Some(path) = pending.pop() {
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_dir() {
                pending.push(path);
                continue;
            }
            let relative = path
                .strip_prefix(dir)
                .unwrap_or(&path)
                .components()
                .map(|component| component.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            let bytes = fs::read(&path)?;
            files.push((relative, blake3::hash(&bytes).to_hex().to_string()));
        }
    }
    files.sort();
    let mut hasher = blake3::Hasher::new();
    for (path, hash) in files {
        hasher.update(path.as_bytes());
        hasher.update(b"\t");
        hasher.update(hash.as_bytes());
        hasher.update(b"\n");
    }
    Ok(hasher.finalize().to_hex().to_string())
}

/// The exact runtime builds the host process carries in itself, `<name>/<version>` each: a
/// phone's APK ships its runtimes inside itself rather than under a bundle root, so an app that
/// names one is installed and runs without the bundle being fetched.
///
/// The host declares them once, before its daemon starts, from the signed manifest it was
/// packaged with ([`carry_in_host`]); nothing else writes this, and no runtime is ever taken on a
/// name alone: every build here is exact (a Tilo runtime is its `+native.<digest>` build, a
/// language runtime the build it was built from).
static CARRIED: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();

/// Why a host's carried runtimes are not what a bundle root can satisfy.
#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum CarriedError {
    #[error(
        "a runtime this host carries must name the exact build, not {0:?}: a Tilo runtime is its \
         `+native.<digest>` build and a language runtime its own `+<flavor>`"
    )]
    Inexact(String),
    #[error("this host declared the runtime builds it carries already")]
    AlreadyDeclared,
}

/// Declare the runtime builds this host carries in itself, as its own signed manifest names them:
/// a phone calls this with the manifest the APK it runs from carries, before its daemon starts.
///
/// # Errors
/// A build is not exact, or the host declared its carried runtimes already.
pub fn carry_in_host(builds: impl IntoIterator<Item = String>) -> Result<(), CarriedError> {
    let builds: Vec<String> = builds.into_iter().collect();
    for build in &builds {
        if !is_exact_build(build) {
            return Err(CarriedError::Inexact(build.clone()));
        }
    }
    CARRIED
        .set(builds)
        .map_err(|_| CarriedError::AlreadyDeclared)
}

/// The exact runtime builds this host carries, `<name>/<version>` each; empty for a host whose
/// runtimes live in the device's bundle root, as a desktop's do.
#[must_use]
pub fn carried_builds() -> &'static [String] {
    CARRIED.get().map_or(&[], Vec::as_slice)
}

/// The build this host carries that satisfies `wanted`, a runtime an app requires
/// (`tilo-runtime/2026.07`, `tilo-runtime/2026.07+native.<digest>`, `tilolang/0.1.0+tilolang`):
/// the same build, or — for an app that names a release — this host's exact build of that
/// release, whose digest its signed manifest gives. `None` for a build this host does not carry.
#[must_use]
pub fn carried(wanted: &str) -> Option<&'static str> {
    carried_builds()
        .iter()
        .find(|build| satisfies(build, wanted))
        .map(String::as_str)
}

/// Whether `build`, a build the host carries, is what `wanted` names: an app that names an exact
/// build runs on that build and no other; one that names a release runs on this host's build of
/// that release, since its exact build is what the host's manifest pins.
fn satisfies(build: &str, wanted: &str) -> bool {
    if build == wanted {
        return true;
    }
    // A language runtime a host carries runs in or beside the host that carries it, against that
    // host's own libraries: it is the build an app linked against one Tilo runtime build names
    // ([`linked_for`]), whichever build that was.
    if linked_build(wanted)
        .and_then(|linked| wanted.strip_suffix(linked))
        .and_then(|language| language.strip_suffix('.'))
        == Some(build)
    {
        return true;
    }
    let Some((wanted_name, wanted_version)) = wanted.split_once('/') else {
        return false;
    };
    // An exact build in `wanted` matches only itself, already handled above.
    if split_abi_version(wanted_version).is_some() || wanted_version.contains('+') {
        return false;
    }
    let Some((build_name, build_version)) = build.split_once('/') else {
        return false;
    };
    build_name == wanted_name
        && split_abi_version(build_version).is_some_and(|(release, _)| release == wanted_version)
}

/// Whether `build` (`<name>/<version>`) is exact: a Tilo runtime `+native.<32 hex>` build, or a
/// language runtime at the build it was built from (`0.1.0+tilolang`).
fn is_exact_build(build: &str) -> bool {
    let Some((name, version)) = build.split_once('/') else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    match split_abi_version(version) {
        Some((release, digest)) => {
            !release.is_empty()
                && digest.len() == ABI_DIGEST_HEX_LEN
                && digest
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        }
        None => version
            .split_once('+')
            .is_some_and(|(release, flavor)| !release.is_empty() && !flavor.is_empty()),
    }
}

#[derive(Default, Debug, Clone)]
pub struct BuildOptions<'a> {
    /// Host root each source path is resolved against; `None` = `/`.
    pub from: Option<&'a Path>,
    /// Target architecture; defaults to [`host_arch`]. Explicit override lets tests fabricate a non-host-arch bundle.
    pub arch: Option<&'a str>,
    /// Path to an identity JSON file (see [`Identity::load`]); if set, the finished bundle is signed.
    pub identity: Option<&'a Path>,
    /// Extra shared objects placed directly under `lib/` by file name —
    /// e.g. `libstd-<hash>.so`, `libruntime_dylib.so` for a thin
    /// (`-C prefer-dynamic`) app. Unlike the loader/libc set (re-bound at
    /// canonical `/lib64` paths for `INTERP`), these sit at the top of
    /// `lib/` so `LD_LIBRARY_PATH=<mount>/lib` resolves them by soname.
    /// Hashed and signature-covered like any other bundle file; absolute
    /// host paths, must exist.
    ///
    /// A loader-set library also given here (the shared runtime includes its
    /// whole `ldd` closure, glibc too) is kept only at `lib/<name>`, where
    /// `LD_LIBRARY_PATH` finds it, not again under its absolute-path shape,
    /// which nothing searches. The loader is the exception: the launcher binds
    /// it from its canonical interpreter path for `INTERP`, and tools that
    /// follow `DT_NEEDED` by soname within `lib/` (the dev VM's cohort check,
    /// the native SDK's linkage check) find it at `lib/<name>`, so an included
    /// loader is kept at both. Either way the two sources must be the same
    /// bytes.
    pub extra_libs: &'a [PathBuf],
    /// Native service executables placed under `bin/` by their exact basename.
    /// Each must be a regular, non-symlink executable. Bytes are hashed into
    /// the same manifest and ABI digest as the libraries; modes are preserved.
    pub extra_bins: &'a [PathBuf],
}

/// Signing identity for [`build_bundle_with`]: a publisher key file
/// ([`registry_types::key_file`]), the same file `tilo-app-package` signs with.
#[derive(Clone)]
pub struct Identity {
    signing_key: ed25519_dalek::SigningKey,
}

impl Identity {
    pub fn load(path: &Path) -> Result<Self, BundleError> {
        let bytes = fs::read(path).map_err(|e| BundleError::IdentityIo(e.to_string()))?;
        Self::from_json_bytes(&bytes)
    }

    pub fn from_json_bytes(bytes: &[u8]) -> Result<Self, BundleError> {
        let text =
            std::str::from_utf8(bytes).map_err(|e| BundleError::IdentityParse(e.to_string()))?;
        let signing_key = registry_types::key_file::parse(text)
            .map_err(|e| BundleError::IdentityParse(e.to_string()))?;
        Ok(Self { signing_key })
    }

    pub fn generate() -> Self {
        let mut rng = UnwrapErr(SysRng);
        Self {
            signing_key: ed25519_dalek::SigningKey::generate(&mut rng),
        }
    }

    pub fn to_json_bytes(&self) -> Vec<u8> {
        registry_types::key_file::encode(&self.signing_key).into_bytes()
    }

    pub fn public_key_bytes(&self) -> [u8; 32] {
        self.signing_key.verifying_key().to_bytes()
    }

    pub fn public_key_hex(&self) -> String {
        hex::encode(self.public_key_bytes())
    }
}

/// Preimage the publisher signs: `blake3(DOMAIN || version || root_hash)`, domain-separated against other blobs.
pub fn signing_preimage(version: &str, root_hash_hex: &str) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new();
    hasher.update(BUNDLE_SIGNING_DOMAIN);
    hasher.update(version.as_bytes());
    hasher.update(root_hash_hex.as_bytes());
    *hasher.finalize().as_bytes()
}

/// Preimage of [`BundleManifest::verity_signature_hex`]:
/// `blake3(VERITY_DOMAIN || version || 0 || root_hash || 0 || lines)`, where
/// `lines` is `<path>\t<verity>\n` for every file with a digest, sorted by
/// path. Payload paths hold no control characters, so the lines parse one way.
pub fn verity_signing_preimage(
    version: &str,
    root_hash_hex: &str,
    files: &[BundleFile],
) -> [u8; 32] {
    let mut sorted: Vec<&BundleFile> = files.iter().filter(|f| f.verity.is_some()).collect();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let mut hasher = blake3::Hasher::new();
    hasher.update(VERITY_SIGNING_DOMAIN);
    hasher.update(version.as_bytes());
    hasher.update(b"\0");
    hasher.update(root_hash_hex.as_bytes());
    hasher.update(b"\0");
    for file in sorted {
        hasher.update(file.path.as_bytes());
        hasher.update(b"\t");
        hasher.update(file.verity.as_deref().unwrap_or_default().as_bytes());
        hasher.update(b"\n");
    }
    *hasher.finalize().as_bytes()
}

pub fn build_bundle(
    out: &Path,
    version: &str,
    from_host: Option<&Path>,
) -> Result<BundleManifest, BundleError> {
    build_bundle_with(
        out,
        version,
        &BuildOptions {
            from: from_host,
            ..Default::default()
        },
    )
}

/// Build (or rebuild) a bundle at `out`.
///
/// `opts.from` overrides the host root each source path resolves against (default `/`), `opts.arch`
/// picks the source-path table, and `opts.identity` signs the bundle. Missing source paths are
/// skipped, but if no source resolves the build fails with `NoSources` so a wrong `--from` or arch
/// mismatch surfaces at once.
///
/// # Errors
///
/// [`BundleError::UnsupportedArch`] with no source-path table, [`BundleError::NoSources`] when none
/// of that architecture's candidate paths exist, [`BundleError::IncludeMissing`] or
/// [`BundleError::IncludeUnnamed`] for a bad `opts.extra_libs` entry, [`BundleError::Io`] while
/// copying, and any error [`Identity::load`] returns.
///
/// [`IncludeUnnamed`]: BundleError::IncludeUnnamed
pub fn build_bundle_with(
    out: &Path,
    version: &str,
    opts: &BuildOptions<'_>,
) -> Result<BundleManifest, BundleError> {
    let (arch, files) = stage_payload(out, opts)?;
    seal(out, version.to_string(), arch, files, opts.identity)
}

/// Build a bundle at `out` that holds `binaries` under `bin/` and `includes` under `lib/`, as
/// [`BuildOptions::extra_libs`] places them, and nothing else: no loader, libc or `ld.so.cache`.
/// `arch` may name several architectures joined by `+`, for universal macOS binaries; a Mac
/// runtime's libraries come in a directory include (`lib/gstreamer/`), loaded relative to the
/// binaries.
///
/// This is the shape of a runtime an app names as its entrypoint runtime. The launcher mounts it
/// beside the app's own runtime and changes no loader path, so the app runtime's loader runs the
/// binary and the binary finds its libraries there; a loader set of its own would be shipped with
/// every version and never read.
///
/// # Errors
///
/// [`BundleError::UnsupportedArch`], [`BundleError::NoSources`] when `binaries` is empty, what
/// [`copy_binaries`] refuses, and [`BundleError::Io`] or an [`Identity::load`] error.
pub fn build_binaries_bundle(
    out: &Path,
    version: &str,
    arch: Option<&str>,
    identity: Option<&Path>,
    binaries: &[PathBuf],
    includes: &[PathBuf],
) -> Result<BundleManifest, BundleError> {
    let arch = arch.unwrap_or_else(|| host_arch());
    if arch
        .split('+')
        .any(|held| host_minimal_paths_for(held).is_none())
    {
        return Err(BundleError::UnsupportedArch(arch.to_string()));
    }
    if binaries.is_empty() {
        return Err(BundleError::NoSources {
            checked: Vec::new(),
        });
    }
    fs::create_dir_all(out)?;
    let mut written = Vec::new();
    copy_binaries(out, binaries, &mut written)?;
    copy_includes(out, includes, &BTreeMap::new(), &mut written)?;
    let files = hash_payload(&written)?;
    seal(out, version.to_string(), arch.to_string(), files, identity)
}

/// Build the runtime build of `release` under `out_root`, named by its ABI: the bundle lands at
/// `<out_root>/<release>+native.<digest>/`, the digest being [`abi_digest`] of the payload, and an
/// existing bundle at that path is replaced.
///
/// # Errors
///
/// [`BundleError::InvalidRelease`] for a release that cannot be a path component or carry the
/// marker, plus everything [`build_bundle_with`] returns.
pub fn build_abi_bundle(
    out_root: &Path,
    release: &str,
    opts: &BuildOptions<'_>,
) -> Result<(BundleManifest, PathBuf), BundleError> {
    if release.is_empty() || release.contains(['/', '+', '\\']) || release.starts_with('.') {
        return Err(BundleError::InvalidRelease(release.to_string()));
    }
    fs::create_dir_all(out_root)?;
    let staging = out_root.join(format!(".staging-{release}-{}", std::process::id()));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    let built = stage_payload(&staging, opts).and_then(|(arch, files)| {
        let version = abi_version(release, &compute_root_hash(&files));
        seal(&staging, version, arch, files, opts.identity)
    });
    let manifest = match built {
        Ok(manifest) => manifest,
        Err(error) => {
            let _ = fs::remove_dir_all(&staging);
            return Err(error);
        }
    };
    let dest = out_root.join(&manifest.version);
    if dest.exists() {
        fs::remove_dir_all(&dest)?;
    }
    fs::rename(&staging, &dest)?;
    Ok((manifest, dest))
}

fn stage_payload(
    out: &Path,
    opts: &BuildOptions<'_>,
) -> Result<(String, Vec<BundleFile>), BundleError> {
    let host_root = opts.from.unwrap_or_else(|| Path::new("/"));
    let arch: &str = opts.arch.unwrap_or_else(|| host_arch());
    let paths = host_minimal_paths_for(arch)
        .ok_or_else(|| BundleError::UnsupportedArch(arch.to_string()))?;
    fs::create_dir_all(out.join("lib"))?;

    // Copy each candidate, tracking what we got so the manifest is deterministic.
    let mut written: Vec<(String, PathBuf)> = Vec::new(); // relative-in-bundle → absolute-in-bundle
    // One copy per soname (see `BuildOptions::extra_libs`).
    let included = included_files(opts.extra_libs);
    let mut loaders: BTreeMap<&str, PathBuf> = BTreeMap::new();

    for src_abs in paths {
        let src = resolve_from(host_root, src_abs);
        if !src.exists() {
            continue;
        }
        let name = src_abs.rsplit('/').next().unwrap_or(src_abs);
        if is_loader(name) {
            loaders.entry(name).or_insert_with(|| src.clone());
        } else if let Some(include) = included.get(name) {
            ensure_same_bytes(name, &src, include)?;
            continue;
        }
        // Preserve the absolute-path shape under `lib/` (e.g.
        // /lib64/libc.so.6 → lib/lib64/libc.so.6) so LD_LIBRARY_PATH plus the
        // loader's own search finds everything with no symlink dances.
        let rel_no_slash = src_abs.trim_start_matches('/');
        let rel_in_bundle = format!("lib/{rel_no_slash}");
        let dst = out.join(&rel_in_bundle);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_file(&src, &dst)?;
        written.push((rel_in_bundle, dst));
    }

    copy_includes(out, opts.extra_libs, &loaders, &mut written)?;
    copy_binaries(out, opts.extra_bins, &mut written)?;

    let cache_src = resolve_from(host_root, HOST_LD_SO_CACHE);
    if cache_src.exists() {
        let rel_in_bundle = "etc/ld.so.cache".to_string();
        let dst = out.join(&rel_in_bundle);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_file(&cache_src, &dst)?;
        written.push((rel_in_bundle, dst));
    }

    if written.is_empty() {
        return Err(BundleError::NoSources {
            checked: paths.iter().map(|p| resolve_from(host_root, p)).collect(),
        });
    }

    Ok((arch.to_string(), hash_payload(&written)?))
}

/// Hash a staged payload, BLAKE3 for identity and fs-verity for launches; returns the files
/// sorted by path.
fn hash_payload(written: &[(String, PathBuf)]) -> Result<Vec<BundleFile>, BundleError> {
    let mut files: Vec<BundleFile> = Vec::with_capacity(written.len());
    for (rel, abs) in written {
        let digests = digest_file(abs, true)?;
        files.push(BundleFile {
            path: rel.clone(),
            hash: digests.blake3,
            size: digests.size,
            verity: digests.verity,
        });
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}

/// Sign (when `identity` is set) and write `bundle.toml` for a staged payload.
fn seal(
    out: &Path,
    version: String,
    arch: String,
    files: Vec<BundleFile>,
    identity: Option<&Path>,
) -> Result<BundleManifest, BundleError> {
    let root_hash = compute_root_hash(&files);

    let (publisher_hex, signature_hex, verity_signature_hex) = match identity {
        Some(id_path) => {
            use ed25519_dalek::Signer;

            let identity = Identity::load(id_path)?;
            let preimage = signing_preimage(&version, &root_hash);
            let sig = identity.signing_key.sign(&preimage);
            let verity_sig = files.iter().any(|f| f.verity.is_some()).then(|| {
                let preimage = verity_signing_preimage(&version, &root_hash, &files);
                hex::encode(identity.signing_key.sign(&preimage).to_bytes())
            });
            (
                Some(identity.public_key_hex()),
                Some(hex::encode(sig.to_bytes())),
                verity_sig,
            )
        }
        None => (None, None, None),
    };

    let manifest = BundleManifest {
        version,
        arch,
        root_hash,
        files,
        produced_at: produced_at()?,
        publisher_hex,
        signature_hex,
        verity_signature_hex,
    };

    let toml =
        toml::to_string_pretty(&manifest).map_err(|e| BundleError::ManifestParse(e.to_string()))?;
    fs::write(out.join(BUNDLE_MANIFEST_FILENAME), toml)?;

    Ok(manifest)
}

#[derive(Default, Debug, Clone)]
pub struct VerifyOptions {
    /// If set, require the bundle to be signed AND its publisher hex to equal this string.
    pub require_publisher: Option<String>,
    /// If set, refuse an unsigned bundle even without a specific required publisher.
    pub require_signature: bool,
    /// If set, refuse a bundle whose `arch` disagrees with this string; `None` accepts any arch.
    pub require_arch: Option<String>,
}

/// Verify an existing bundle: recompute every file's hash + the root
/// hash and compare against `bundle.toml`; returns the parsed
/// manifest on success.
///
/// Signature policy: a present signature must verify, but an unsigned
/// bundle is accepted — use [`verify_bundle_with`] with
/// `require_signature=true` to refuse those.
///
/// # Errors
///
/// See [`verify_bundle_with`].
pub fn verify_bundle(root: &Path) -> Result<BundleManifest, BundleError> {
    verify_bundle_with(root, &VerifyOptions::default())
}

/// Full-featured verify. See [`VerifyOptions`].
///
/// # Errors
///
/// Returns [`BundleError::ManifestMissing`]/[`ManifestParse`] if
/// `bundle.toml` is absent or malformed; [`BundleError::ArchMismatch`]
/// if `opts.require_arch` is set and disagrees; [`BundleError::FileMissing`]/
/// [`FileUnlisted`]/[`HashMismatch`] if the on-disk payload and the
/// manifest disagree; [`BundleError::NotSigned`] if `opts` requires a
/// signature the bundle lacks; and [`BundleError::SignatureFieldMalformed`]/
/// [`BadSignature`]/[`PublisherMismatch`] if a present signature is
/// malformed, doesn't verify, or names the wrong publisher.
///
/// [`ManifestParse`]: BundleError::ManifestParse
/// [`FileUnlisted`]: BundleError::FileUnlisted
/// [`HashMismatch`]: BundleError::HashMismatch
/// [`BadSignature`]: BundleError::BadSignature
/// [`PublisherMismatch`]: BundleError::PublisherMismatch
pub fn verify_bundle_with(
    root: &Path,
    opts: &VerifyOptions,
) -> Result<BundleManifest, BundleError> {
    verify_bundle_impl(root, opts, PayloadMode::Hash).map(|(manifest, _, _)| manifest)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PayloadCheck {
    /// Files accepted by their kernel-measured fs-verity digest, unread.
    pub by_verity: usize,
    /// Files accepted by the identity a full verification recorded for them
    /// ([`VerificationRecord`]), unread.
    pub by_record: usize,
    pub hashed: usize,
    pub hashed_bytes: u64,
}

/// [`verify_bundle_with`] for the launch path: the same checks and the same guarantee that every
/// payload byte is the signed byte, without reading what fs-verity already vouches for.
///
/// A file is accepted unread only when the manifest's [`BundleManifest::verity_signature_hex`]
/// verifies against the bundle's publisher, the file has fs-verity enabled, and the kernel's measured
/// digest equals the signed [`BundleFile::verity`]. fs-verity makes the file immutable and checks
/// every page read against the measured tree, so equal digests mean equal bytes while the file
/// exists. Everything else is hashed as [`verify_bundle_with`] does.
///
/// # Errors
///
/// Everything [`verify_bundle_with`] returns, plus [`BundleError::BadVeritySignature`].
pub fn verify_bundle_verity_with(
    root: &Path,
    opts: &VerifyOptions,
) -> Result<(BundleManifest, PayloadCheck), BundleError> {
    verify_bundle_impl(root, opts, PayloadMode::Recorded(None))
        .map(|(manifest, check, _)| (manifest, check))
}

/// [`verify_bundle_with`] for a bundle a person installed into their own store, on a launch's critical
/// path.
///
/// Reads no payload byte a previous launch already proved: a file is accepted unread when the kernel
/// vouches for it (as [`verify_bundle_verity_with`]) or when `records` holds a record with the same
/// inode, size, modification and change times ([`VerificationRecord`]). Everything else is hashed,
/// and the verification that proved every file is recorded in `records`, a directory the sandboxed
/// apps cannot write; `None` neither records nor trusts a record.
///
/// # Errors
///
/// Everything [`verify_bundle_with`] returns.
pub fn verify_bundle_recorded_with(
    root: &Path,
    opts: &VerifyOptions,
    records: Option<&Path>,
) -> Result<(BundleManifest, PayloadCheck), BundleError> {
    let record = records.and_then(|dir| {
        bundle_root_hash(root)
            .ok()
            .and_then(|hash| record::VerificationRecord::read(dir, &hash))
    });
    let (manifest, check, fresh) =
        verify_bundle_impl(root, opts, PayloadMode::Recorded(record.as_ref()))?;
    if let (Some(dir), Some(fresh)) = (records, fresh) {
        // The bundle is verified either way; what a failed write costs is the
        // next launch's skip, and the next launch logs the full hash again.
        fresh.write(dir).ok();
    }
    Ok((manifest, check))
}

/// The root hash a bundle's manifest names, without verifying anything: what
/// names its record.
fn bundle_root_hash(root: &Path) -> Result<String, BundleError> {
    let manifest_path = root.join(BUNDLE_MANIFEST_FILENAME);
    let text = fs::read_to_string(&manifest_path).map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            BundleError::ManifestMissing {
                path: manifest_path,
            }
        } else {
            BundleError::Io(error)
        }
    })?;
    let manifest: BundleManifest =
        toml::from_str(&text).map_err(|e| BundleError::ManifestParse(e.to_string()))?;
    Ok(manifest.root_hash)
}

/// Enable fs-verity on every payload file of the bundle at `root` that
/// `manifest` gives a digest, so [`verify_bundle_verity_with`] can trust it
/// unread. Enabling makes the file immutable and has the kernel read it once
/// to build its Merkle tree. Call it after a full verification: it does not
/// check the bytes itself (a file whose bytes differ measures a different
/// digest and is hashed at launch, then refused).
///
/// # Errors
///
/// The first file the kernel refuses: `ErrorKind::Unsupported` where the
/// filesystem has no fs-verity (launches then hash the payload as before), or
/// `InvalidInput` for a manifest path that leaves the bundle.
pub fn enable_bundle_verity(root: &Path, manifest: &BundleManifest) -> std::io::Result<usize> {
    let mut enabled = 0usize;
    for file in manifest.files.iter().filter(|f| f.verity.is_some()) {
        if !valid_payload_path(&file.path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("payload path {} leaves the bundle", file.path),
            ));
        }
        verity::enable(&root.join(&file.path))?;
        enabled = enabled.saturating_add(1);
    }
    Ok(enabled)
}

/// Make the programs of the bundle at `root` executable: its dynamic loaders, which the launcher
/// binds at the interpreter path every sandboxed binary execs through, and the programs under
/// `bin/`, which a bundle only takes in executable. A package's payload carries no file modes, so a
/// bundle unpacked from one would otherwise hold a loader the kernel refuses to run.
///
/// # Errors
///
/// The first file whose mode cannot be read or set, or `InvalidInput` for a manifest path that
/// leaves the bundle.
pub fn restore_program_modes(root: &Path, manifest: &BundleManifest) -> std::io::Result<()> {
    for file in &manifest.files {
        let name = file.path.rsplit('/').next().unwrap_or(&file.path);
        if !(file.path.starts_with("bin/") || is_loader(name)) {
            continue;
        }
        if !valid_payload_path(&file.path) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!("payload path {} leaves the bundle", file.path),
            ));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let path = root.join(&file.path);
            let mut mode = fs::metadata(&path)?.permissions();
            if mode.mode() & 0o111 != 0o111 {
                mode.set_mode(mode.mode() | 0o111);
                fs::set_permissions(&path, mode)?;
            }
        }
    }
    Ok(())
}

/// Verify a bundle's signed manifest, file set and sizes without reading every
/// payload byte. This is appropriate only when the caller independently proves
/// the payload is immutable (the launcher uses it for root-owned system
/// bundles). User-controlled bundles must use [`verify_bundle_with`] or
/// [`verify_bundle_verity_with`].
///
/// # Errors
///
/// Returns the same manifest, file-shape, architecture, and signature errors
/// as [`verify_bundle_with`], plus [`BundleError::SizeMismatch`] when a listed
/// file's length differs. It deliberately does not detect equal-sized content
/// changes; the caller's immutability proof is the protection against those.
pub fn verify_bundle_metadata_with(
    root: &Path,
    opts: &VerifyOptions,
) -> Result<BundleManifest, BundleError> {
    verify_bundle_impl(root, opts, PayloadMode::Size).map(|(manifest, _, _)| manifest)
}

/// Verify a bundle's signed manifest on its own, with no payload file at hand:
/// its file list is the one its root hash names, its version's ABI digest is
/// that root's, and its signatures verify under `opts`. What it then vouches
/// for is each listed file's BLAKE3, so a caller holding some of the files
/// checks each against [`BundleManifest::files`]: what takes one directory
/// of a bundle without the hundreds of megabytes beside it.
///
/// # Errors
///
/// The manifest, architecture and signature errors [`verify_bundle_with`]
/// returns, and [`BundleError::InvalidPayloadPath`] for a listed path that
/// leaves the bundle or is listed twice.
pub fn verify_bundle_manifest(
    manifest: &BundleManifest,
    opts: &VerifyOptions,
) -> Result<(), BundleError> {
    if let Some(required) = opts.require_arch.as_deref()
        && !manifest.runs_on(required)
    {
        return Err(BundleError::ArchMismatch {
            actual: manifest.arch.clone(),
            host: required.to_string(),
        });
    }
    let mut listed = BTreeSet::new();
    for file in &manifest.files {
        if !valid_payload_path(&file.path) || !listed.insert(file.path.as_str()) {
            return Err(BundleError::InvalidPayloadPath {
                path: file.path.clone(),
            });
        }
    }
    let mut sorted = manifest.files.clone();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let computed = compute_root_hash(&sorted);
    if computed != manifest.root_hash {
        return Err(BundleError::HashMismatch {
            expected: manifest.root_hash.clone(),
            computed,
        });
    }
    verify_abi_digest(manifest)?;
    verify_manifest_signature(manifest, opts)?;
    verify_verity_signature(manifest)?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PayloadMode<'a> {
    Hash,
    /// Compare sizes only; the caller proves immutability.
    Size,
    /// Trust a signed, kernel-measured fs-verity digest where the kernel has
    /// one, then the identity a full verification recorded where `Some`
    /// holds one for the file, and hash every other file.
    Recorded(Option<&'a record::VerificationRecord>),
}

fn verify_bundle_impl(
    root: &Path,
    opts: &VerifyOptions,
    mode: PayloadMode<'_>,
) -> Result<
    (
        BundleManifest,
        PayloadCheck,
        Option<record::VerificationRecord>,
    ),
    BundleError,
> {
    let manifest_path = root.join(BUNDLE_MANIFEST_FILENAME);
    if !manifest_path.exists() {
        return Err(BundleError::ManifestMissing {
            path: manifest_path,
        });
    }
    let text = fs::read_to_string(&manifest_path)?;
    let manifest: BundleManifest =
        toml::from_str(&text).map_err(|e| BundleError::ManifestParse(e.to_string()))?;

    if let Some(required) = opts.require_arch.as_deref()
        && !manifest.runs_on(required)
    {
        return Err(BundleError::ArchMismatch {
            actual: manifest.arch,
            host: required.to_string(),
        });
    }

    // A launch checks the verity signature before it relies on any digest
    // under it; the other modes check it last, after the signature they
    // always checked. Every mode refuses a bad one, so the install-time
    // verification vouches for what a launch trusts.
    let recorded = matches!(mode, PayloadMode::Recorded(_));
    let verity_signed = recorded && verify_verity_signature(&manifest)?;
    let record = match mode {
        PayloadMode::Recorded(record) => record,
        _ => None,
    };
    let mut check = PayloadCheck::default();

    // Recompute per-file hashes and compare against disk: a listed file
    // missing on disk is corruption; an unlisted file present is suspect
    // (unknown-provenance content in a content-addressed dir).
    let mut on_disk: BTreeMap<String, PathBuf> = BTreeMap::new();
    walk_payload(root, &mut on_disk)?;
    // The manifest itself lives at the root; don't treat it as payload.
    on_disk.remove(BUNDLE_MANIFEST_FILENAME);

    let mut unread = list_payload(
        root,
        &manifest,
        &mut on_disk,
        mode,
        verity_signed,
        record,
        &mut check,
    )?;
    if let Some((path, _)) = on_disk.into_iter().next() {
        return Err(BundleError::FileUnlisted { path });
    }
    unread.prove(&mut check)?;
    let UnreadPayload {
        identities,
        identities_complete,
        ..
    } = unread;

    // Root hash is what the signature covers, so it's checked BEFORE the
    // signature — a tampered manifest that shifts root_hash without
    // updating files (or vice versa) fails here.
    let mut sorted = manifest.files.clone();
    sorted.sort_by(|a, b| a.path.cmp(&b.path));
    let computed = compute_root_hash(&sorted);
    if computed != manifest.root_hash {
        return Err(BundleError::HashMismatch {
            expected: manifest.root_hash.clone(),
            computed,
        });
    }
    verify_abi_digest(&manifest)?;

    verify_manifest_signature(&manifest, opts)?;
    if !recorded {
        verify_verity_signature(&manifest)?;
    }
    // A record is written only for what this verification proved from the
    // bytes themselves: one made of identities a record vouched for would
    // renew evidence for a file nothing has read in a long time.
    let fresh = (recorded && identities_complete && check.hashed > 0)
        .then(|| record::VerificationRecord::new(&manifest.root_hash, identities));
    Ok((manifest, check, fresh))
}

struct UnreadPayload<'a> {
    to_hash: Vec<(PathBuf, &'a BundleFile)>,
    /// The identity of every listed file, as this verification found it: what
    /// the record a later launch reads is made of. A file whose bytes are
    /// read gets its identity from the descriptor it was read through; one
    /// accepted unread is identified where it was listed.
    identities: Vec<(String, FileIdentity)>,
    /// Whether every listed file got that identity here, rather than through
    /// something that vouched for it.
    identities_complete: bool,
}

impl UnreadPayload<'_> {
    /// Read every file that was not accepted unread, and refuse the first one
    /// whose bytes differ from the manifest.
    fn prove(&mut self, check: &mut PayloadCheck) -> Result<(), BundleError> {
        for (digests, expected) in hash_payload_files(&self.to_hash)? {
            check.hashed = check.hashed.saturating_add(1);
            check.hashed_bytes = check.hashed_bytes.saturating_add(digests.size);
            if digests.blake3 != expected.hash {
                return Err(BundleError::HashMismatch {
                    expected: expected.hash.clone(),
                    computed: digests.blake3,
                });
            }
            match digests.identity {
                Some(identity) => self.identities.push((expected.path.clone(), identity)),
                None => self.identities_complete = false,
            }
        }
        Ok(())
    }
}

/// Check that every listed file is on disk as a regular file, take the ones
/// that must be read into an [`UnreadPayload`], and leave in `on_disk` what
/// the payload holds beyond the manifest.
fn list_payload<'a>(
    root: &Path,
    manifest: &'a BundleManifest,
    on_disk: &mut BTreeMap<String, PathBuf>,
    mode: PayloadMode<'_>,
    verity_signed: bool,
    record: Option<&record::VerificationRecord>,
    check: &mut PayloadCheck,
) -> Result<UnreadPayload<'a>, BundleError> {
    let mut unread = UnreadPayload {
        to_hash: Vec::new(),
        identities: Vec::new(),
        identities_complete: true,
    };
    let mut listed = BTreeSet::new();
    for expected in &manifest.files {
        if !valid_payload_path(&expected.path) || !listed.insert(expected.path.as_str()) {
            return Err(BundleError::InvalidPayloadPath {
                path: expected.path.clone(),
            });
        }
        let abs = root.join(&expected.path);
        if !abs.exists() {
            return Err(BundleError::FileMissing {
                path: expected.path.clone(),
            });
        }
        if !fs::symlink_metadata(&abs)?.file_type().is_file() {
            return Err(BundleError::NonRegularFile {
                path: expected.path.clone(),
            });
        }
        on_disk.remove(&expected.path);
        let now = FileIdentity::of_path(&abs).ok().flatten();
        match accept_unread(expected, &abs, mode, verity_signed, record, now, check)? {
            Accepted::Unread(identity) => match identity {
                Some(identity) => unread.identities.push((expected.path.clone(), identity)),
                None => unread.identities_complete = false,
            },
            Accepted::Read => unread.to_hash.push((abs, expected)),
        }
    }
    Ok(unread)
}

enum Accepted {
    /// Established without reading it, with the file's identity as this pass
    /// saw it.
    Unread(Option<FileIdentity>),
    Read,
}

/// Establish one listed file without reading it: by the kernel's fs-verity
/// digest, by the identity a record kept, or by size alone for a caller that
/// proved the payload is immutable.
fn accept_unread(
    expected: &BundleFile,
    abs: &Path,
    mode: PayloadMode<'_>,
    verity_signed: bool,
    record: Option<&record::VerificationRecord>,
    now: Option<FileIdentity>,
    check: &mut PayloadCheck,
) -> Result<Accepted, BundleError> {
    let by_verity = verity_signed
        && expected
            .verity
            .as_deref()
            .is_some_and(|digest| verity_vouches(abs, expected.size, digest));
    let by_record = !by_verity
        && record.is_some_and(|record| {
            now.is_some_and(|now| now.len == expected.size && record.holds(&expected.path, now))
        });
    if by_verity {
        check.by_verity = check.by_verity.saturating_add(1);
        return Ok(Accepted::Unread(now));
    }
    if by_record {
        check.by_record = check.by_record.saturating_add(1);
        return Ok(Accepted::Unread(now));
    }
    if mode == PayloadMode::Size {
        let actual = abs.metadata()?.len();
        if actual != expected.size {
            return Err(BundleError::SizeMismatch {
                path: expected.path.clone(),
                expected: expected.size,
                actual,
            });
        }
        return Ok(Accepted::Unread(now));
    }
    Ok(Accepted::Read)
}

/// Whether the file at `path` is a regular file of `size` bytes whose
/// kernel-measured fs-verity digest is `expected`. Reads no file data.
fn verity_vouches(path: &Path, size: u64, expected: &str) -> bool {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_CLOEXEC);
    }
    let Ok(file) = options.open(path) else {
        return false;
    };
    file.metadata()
        .is_ok_and(|meta| meta.is_file() && meta.len() == size)
        && verity::measure(&file).is_some_and(|digest| hex::encode(digest) == expected)
}

/// Whether the manifest carries a valid fs-verity signature: `false` when it
/// has none, an error when it has one that does not verify against the
/// embedded publisher.
fn verify_verity_signature(manifest: &BundleManifest) -> Result<bool, BundleError> {
    use ed25519_dalek::Verifier;

    let Some(sig_hex) = manifest.verity_signature_hex.as_deref() else {
        return Ok(false);
    };
    let publisher_hex = manifest
        .publisher_hex
        .as_deref()
        .ok_or(BundleError::BadVeritySignature)?;
    let pub_bytes: [u8; 32] = decode_fixed_hex(publisher_hex, "publisher_hex")?;
    let sig_bytes: [u8; 64] = decode_fixed_hex(sig_hex, "verity_signature_hex")?;
    let vk = ed25519_dalek::VerifyingKey::from_bytes(&pub_bytes).map_err(|e| {
        BundleError::SignatureFieldMalformed {
            field: "publisher_hex",
            reason: e.to_string(),
        }
    })?;
    let sig = ed25519_dalek::Signature::from_bytes(&sig_bytes);
    let preimage = verity_signing_preimage(&manifest.version, &manifest.root_hash, &manifest.files);
    vk.verify(&preimage, &sig)
        .map(|()| true)
        .map_err(|_| BundleError::BadVeritySignature)
}

/// A version that names an ABI digest must name its own payload's: the
/// digest is what apps are matched against, so a bundle claiming another
/// build's digest would load apps it cannot run.
fn verify_abi_digest(manifest: &BundleManifest) -> Result<(), BundleError> {
    let Some((_, claimed)) = split_abi_version(&manifest.version) else {
        return Ok(());
    };
    let computed = abi_digest(&manifest.root_hash);
    if claimed == computed {
        Ok(())
    } else {
        Err(BundleError::AbiDigestMismatch {
            version: manifest.version.clone(),
            claimed: claimed.to_string(),
            computed,
        })
    }
}

fn verify_manifest_signature(
    manifest: &BundleManifest,
    opts: &VerifyOptions,
) -> Result<(), BundleError> {
    let need_sig = opts.require_signature || opts.require_publisher.is_some();
    match (
        manifest.publisher_hex.as_deref(),
        manifest.signature_hex.as_deref(),
    ) {
        (Some(publisher_hex), Some(sig_hex)) => {
            use ed25519_dalek::Verifier;

            let pub_bytes: [u8; 32] = decode_fixed_hex(publisher_hex, "publisher_hex")?;
            let sig_bytes: [u8; 64] = decode_fixed_hex(sig_hex, "signature_hex")?;

            let vk = ed25519_dalek::VerifyingKey::from_bytes(&pub_bytes).map_err(|e| {
                BundleError::SignatureFieldMalformed {
                    field: "publisher_hex",
                    reason: e.to_string(),
                }
            })?;
            let sig = ed25519_dalek::Signature::from_bytes(&sig_bytes);
            let preimage = signing_preimage(&manifest.version, &manifest.root_hash);
            if vk.verify(&preimage, &sig).is_err() {
                return Err(BundleError::BadSignature);
            }

            if let Some(required) = opts.require_publisher.as_deref()
                && !eq_hex_ignore_case(publisher_hex, required)
            {
                return Err(BundleError::PublisherMismatch {
                    required: required.to_string(),
                    actual: publisher_hex.to_string(),
                });
            }
        }
        _ if need_sig => return Err(BundleError::NotSigned),
        _ => {}
    }
    Ok(())
}

fn valid_payload_path(path: &str) -> bool {
    !path.is_empty()
        && path != BUNDLE_MANIFEST_FILENAME
        && !path.contains('\\')
        && !path.chars().any(char::is_control)
        && path
            .split('/')
            .all(|component| !component.is_empty() && component != "." && component != "..")
}

fn decode_fixed_hex<const N: usize>(s: &str, field: &'static str) -> Result<[u8; N], BundleError> {
    let raw = hex::decode(s).map_err(|e| BundleError::SignatureFieldMalformed {
        field,
        reason: e.to_string(),
    })?;
    if raw.len() != N {
        return Err(BundleError::SignatureFieldMalformed {
            field,
            reason: format!("expected {N} bytes, got {}", raw.len()),
        });
    }
    let mut out = [0u8; N];
    out.copy_from_slice(&raw);
    Ok(out)
}

fn eq_hex_ignore_case(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn walk_payload(root: &Path, out: &mut BTreeMap<String, PathBuf>) -> std::io::Result<()> {
    fn recurse(
        base: &Path,
        cur: &Path,
        out: &mut BTreeMap<String, PathBuf>,
    ) -> std::io::Result<()> {
        for entry in fs::read_dir(cur)? {
            let entry = entry?;
            let path = entry.path();
            let ty = entry.file_type()?;
            if ty.is_dir() {
                recurse(base, &path, out)?;
            } else {
                let rel = path
                    .strip_prefix(base)
                    .unwrap_or(&path)
                    .to_string_lossy()
                    .replace('\\', "/");
                out.insert(rel, path);
            }
        }
        Ok(())
    }
    recurse(root, root, out)
}

/// BLAKE3 root: hash of the newline-delimited "<path>\t<file-hash>"
/// concatenation, sorted by path — stable across mtime/permissions/traversal order.
fn compute_root_hash(files: &[BundleFile]) -> String {
    let mut hasher = blake3::Hasher::new();
    for f in files {
        hasher.update(f.path.as_bytes());
        hasher.update(b"\t");
        hasher.update(f.hash.as_bytes());
        hasher.update(b"\n");
    }
    hasher.finalize().to_hex().to_string()
}

struct FileDigests {
    /// BLAKE3, hex: the file's identity in the manifest and the root hash.
    blake3: String,
    verity: Option<String>,
    size: u64,
    /// The identity of the inode these bytes were read from, when it held
    /// still across the read: what a record may claim was verified. `None`
    /// when the file changed while it was read, or this platform cannot
    /// identify an open file.
    identity: Option<FileIdentity>,
}

/// Read `path` once, BLAKE3-hashing it and, with `with_verity`, computing its
/// fs-verity digest.
/// BLAKE3-hash every file in `files`, spread over the machine's cores, and
/// return the digests in the order given. Every byte of every file is still
/// read and hashed; only the order and the threads change. A launch hashed
/// a 370 MB runtime on one core (0.3 s warm, seconds with a cold page cache);
/// the files are independent, so the cores and the disk's queue depth are
/// used together. On failure the error of the earliest file in `files` wins,
/// as it did when they were hashed one after another.
///
/// # Errors
///
/// The first (in `files` order) file that cannot be read.
fn hash_payload_files<'a>(
    files: &[(PathBuf, &'a BundleFile)],
) -> Result<Vec<(FileDigests, &'a BundleFile)>, BundleError> {
    use std::sync::atomic::{AtomicUsize, Ordering};

    let workers = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .clamp(1, MAX_HASH_WORKERS)
        .min(files.len());
    if workers <= 1 {
        return files
            .iter()
            .map(|(path, expected)| Ok((digest_file(path, false)?, *expected)))
            .collect();
    }
    let mut order: Vec<usize> = (0..files.len()).collect();
    order.sort_by_key(|&index| std::cmp::Reverse(files.get(index).map_or(0, |f| f.1.size)));
    let next = AtomicUsize::new(0);
    let done = std::thread::scope(|scope| {
        let handles: Vec<_> = (0..workers)
            .map(|_| {
                scope.spawn(|| {
                    let mut mine = Vec::new();
                    loop {
                        let slot = next.fetch_add(1, Ordering::Relaxed);
                        let Some(&index) = order.get(slot) else { break };
                        let Some((path, _)) = files.get(index) else {
                            break;
                        };
                        let digest = digest_file(path, false);
                        let failed = digest.is_err();
                        mine.push((index, digest));
                        if failed {
                            next.store(order.len(), Ordering::Relaxed);
                            break;
                        }
                    }
                    mine
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_default())
            .collect::<Vec<_>>()
    });
    let mut results: Vec<Option<Result<FileDigests, BundleError>>> =
        std::iter::repeat_with(|| None).take(files.len()).collect();
    for (index, digest) in done.into_iter().flatten() {
        if let Some(slot) = results.get_mut(index) {
            *slot = Some(digest);
        }
    }
    if let Some(error) = results.iter_mut().find_map(|result| match result.take() {
        Some(Err(error)) => Some(error),
        other => {
            *result = other;
            None
        }
    }) {
        return Err(error);
    }
    files
        .iter()
        .zip(results)
        .map(|((_, expected), result)| match result {
            Some(Ok(digests)) => Ok((digests, *expected)),
            _ => Err(BundleError::Io(std::io::Error::other(
                "payload hashing was interrupted",
            ))),
        })
        .collect()
}

/// Most threads one verification hashes with: enough to saturate an `NVMe`
/// queue and several big cores, few enough not to starve the desktop.
const MAX_HASH_WORKERS: usize = 8;

/// The largest program a bundle carries. A bound, not a budget: the tilolang
/// runtime host links the whole runtime, a release build with line tables
/// passes 64 MiB and a debug build with full debug info passes 256 MiB, so the
/// bound leaves both room to grow.
const MAX_INCLUDED_BINARY_BYTES: u64 = 1 << 30;

fn digest_file(path: &Path, with_verity: bool) -> Result<FileDigests, BundleError> {
    let mut f = fs::File::open(path)?;
    // Taken from the open descriptor, before and after the read: what a
    // record may name is the inode these bytes came from, and only while it
    // held still.
    let before = FileIdentity::of_file(&f).ok();
    let mut hasher = blake3::Hasher::new();
    let mut verity = with_verity.then(verity::VerityHasher::new);
    let mut buf = vec![0u8; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = f.read(&mut buf)?;
        if n == 0 {
            break;
        }
        // `Read::read` never returns more bytes than the buffer it was
        // given, so `n` is always in-bounds; `.get()` + an empty
        // fallback avoids indexing without changing behaviour.
        let bytes = buf.get(..n).unwrap_or_default();
        hasher.update(bytes);
        if let Some(verity) = verity.as_mut() {
            verity.update(bytes);
        }
        total = total.saturating_add(n as u64);
    }
    let after = FileIdentity::of_file(&f).ok();
    Ok(FileDigests {
        blake3: hasher.finalize().to_hex().to_string(),
        verity: verity.map(|verity| hex::encode(verity.finalize())),
        size: total,
        identity: before.filter(|before| Some(*before) == after),
    })
}

/// Whether `name` is a dynamic loader (`ld-linux-x86-64.so.2`,
/// `ld-linux-aarch64.so.1`, `ld-linux.so.2`): what the launcher binds at a
/// canonical interpreter path rather than finding through `LD_LIBRARY_PATH`.
fn is_loader(name: &str) -> bool {
    name.starts_with("ld-linux")
}

fn included_files(includes: &[PathBuf]) -> BTreeMap<&str, &Path> {
    let mut files = BTreeMap::new();
    for include in includes {
        if let Some(name) = include.file_name().and_then(|name| name.to_str())
            && include.is_file()
        {
            files.entry(name).or_insert(include.as_path());
        }
    }
    files
}

/// Fail unless `first` and `second`, two sources of the one library `name`,
/// hold the same bytes: a loader must never be signed beside a C library
/// from another build.
fn ensure_same_bytes(name: &str, first: &Path, second: &Path) -> Result<(), BundleError> {
    if digest_file(first, false)?.blake3 == digest_file(second, false)?.blake3 {
        return Ok(());
    }
    Err(BundleError::IncludeConflict {
        name: name.to_string(),
        first: first.to_path_buf(),
        second: second.to_path_buf(),
    })
}

/// Extra libs (libstd, `libruntime_dylib.so`) copy verbatim to the top of
/// `lib/` by file name for soname resolution via `LD_LIBRARY_PATH` — unlike
/// the loader/libc set, these are explicit absolute paths, not resolved
/// against the host root. A directory (an engine with its resources) keeps
/// its tree under `lib/<name>/`. Repeated source paths are copied once. An
/// include named like a loader in `loaders` (name → source) must be that
/// loader's bytes.
fn copy_includes(
    out: &Path,
    includes: &[PathBuf],
    loaders: &BTreeMap<&str, PathBuf>,
    written: &mut Vec<(String, PathBuf)>,
) -> Result<(), BundleError> {
    let mut sources = BTreeSet::new();
    for extra in includes {
        if !sources.insert(extra) {
            continue;
        }
        let name = extra
            .file_name()
            .ok_or_else(|| BundleError::IncludeUnnamed {
                path: extra.clone(),
            })?
            .to_string_lossy()
            .to_string();
        if extra.is_dir() {
            copy_tree(
                extra,
                &out.join("lib").join(&name),
                &format!("lib/{name}"),
                written,
            )?;
            continue;
        }
        if !extra.exists() {
            return Err(BundleError::IncludeMissing {
                path: extra.clone(),
            });
        }
        if let Some(loader) = loaders.get(name.as_str()) {
            ensure_same_bytes(&name, loader, extra)?;
        }
        let rel_in_bundle = format!("lib/{name}");
        let dst = out.join(&rel_in_bundle);
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        copy_payload_file(extra, dst, rel_in_bundle, written)?;
    }
    Ok(())
}

fn copy_binaries(
    out: &Path,
    binaries: &[PathBuf],
    written: &mut Vec<(String, PathBuf)>,
) -> Result<(), BundleError> {
    let mut names = BTreeMap::new();
    for source in binaries {
        let invalid = || BundleError::IncludeInvalidBinary {
            path: source.clone(),
        };
        let name = source
            .file_name()
            .and_then(|name| name.to_str())
            .ok_or_else(invalid)?;
        if name.is_empty()
            || name.starts_with('.')
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
        {
            return Err(invalid());
        }
        let metadata = fs::symlink_metadata(source).map_err(|_| invalid())?;
        if !metadata.is_file() || metadata.len() == 0 {
            return Err(invalid());
        }
        if metadata.len() > MAX_INCLUDED_BINARY_BYTES {
            return Err(BundleError::IncludeBinaryTooLarge {
                path: source.clone(),
                bytes: metadata.len(),
                limit: MAX_INCLUDED_BINARY_BYTES,
            });
        }
        if !binary_is_executable(&metadata, name) {
            return Err(invalid());
        }
        if let Some(prior) = names.insert(name, source) {
            if prior != source {
                return Err(BundleError::IncludeDuplicateBinary { name: name.into() });
            }
            continue;
        }
        let relative = format!("bin/{name}");
        fs::create_dir_all(out.join("bin"))?;
        let destination = out.join(&relative);
        copy_file(source, &destination)?;
        written.push((relative, destination));
    }
    Ok(())
}

fn binary_is_executable(metadata: &fs::Metadata, name: &str) -> bool {
    // A Windows program's libraries sit beside it in `bin/` and are loaded, not run, and Windows
    // carries no mode to mark one with.
    if name.to_ascii_lowercase().ends_with(".dll") {
        return true;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        false
    }
}

fn copy_tree(
    src: &Path,
    dst: &Path,
    rel: &str,
    written: &mut Vec<(String, PathBuf)>,
) -> Result<(), BundleError> {
    fs::create_dir_all(dst)?;
    let mut entries = fs::read_dir(src)?.collect::<Result<Vec<_>, _>>()?;
    entries.sort_by_key(fs::DirEntry::file_name);
    for entry in entries {
        let kind = entry.file_type()?;
        let name = entry.file_name().to_string_lossy().to_string();
        let (from, to, rel) = (entry.path(), dst.join(&name), format!("{rel}/{name}"));
        if kind.is_dir() {
            copy_tree(&from, &to, &rel, written)?;
        } else if kind.is_file() {
            copy_payload_file(&from, to, rel, written)?;
        } else {
            return Err(BundleError::IncludeSpecialFile { path: from });
        }
    }
    Ok(())
}

/// Includes can name the same destination through different source paths.
/// Keep identical bytes once, but never silently replace a library already
/// selected for the bundle or emit duplicate manifest entries.
fn copy_payload_file(
    src: &Path,
    dst: PathBuf,
    rel: String,
    written: &mut Vec<(String, PathBuf)>,
) -> Result<(), BundleError> {
    if let Some((_, first)) = written.iter().find(|(path, _)| path == &rel) {
        return ensure_same_bytes(&rel, first, src);
    }
    copy_file(src, &dst)?;
    written.push((rel, dst));
    Ok(())
}

fn copy_file(src: &Path, dst: &Path) -> Result<(), BundleError> {
    // `fs::copy` follows symlinks (intentional): the bundle must capture
    // actual bytes so a sandbox mount doesn't depend on the symlink
    // target being reachable.
    fs::copy(src, dst)?;
    Ok(())
}

fn resolve_from(host_root: &Path, abs: &str) -> PathBuf {
    if host_root == Path::new("/") {
        return PathBuf::from(abs);
    }
    // Strip the leading slash so `join()` doesn't discard host_root.
    let rel = abs.trim_start_matches('/');
    host_root.join(rel)
}

fn produced_at() -> Result<u64, BundleError> {
    produced_at_from(std::env::var("SOURCE_DATE_EPOCH"))
}

fn produced_at_from(value: Result<String, std::env::VarError>) -> Result<u64, BundleError> {
    match value {
        Ok(value) => value
            .parse()
            .map_err(|_| BundleError::InvalidSourceDateEpoch(value)),
        Err(std::env::VarError::NotPresent) => Ok(unix_now()),
        Err(std::env::VarError::NotUnicode(value)) => Err(BundleError::InvalidSourceDateEpoch(
            value.to_string_lossy().into_owned(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tilo_test_env::SpawnUnderEnvLock as _;

    tilo_test_env::scenario! {
        #[cfg(unix)]
        fn binaries_in_a_bundle_are_executable_signed_and_refused_when_ambiguous;

        phase included_launcher_is_executable_and_covered_by_signed_runtime_identity;
        {
            use std::os::unix::fs::PermissionsExt;
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let launcher = host.path().join("tilo-launcher");
            fs::write(&launcher, b"launcher compiled for this runtime").unwrap();
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
            let identity = Identity::generate();
            let identity_path = host.path().join("identity.json");
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();
            let out = tempfile::tempdir().unwrap();
            let (manifest, bundle) = build_abi_bundle(
                out.path(),
                "2026.07",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: Some(&identity_path),
                    extra_bins: std::slice::from_ref(&launcher),
                    ..BuildOptions::default()
                },
            )
            .unwrap();
            assert!(
                manifest
                    .files
                    .iter()
                    .any(|file| file.path == "bin/tilo-launcher")
            );
            assert!(
                !manifest
                    .files
                    .iter()
                    .any(|file| file.path == "lib/tilo-launcher")
            );
            let packaged = bundle.join("bin/tilo-launcher");
            assert_eq!(
                fs::metadata(&packaged).unwrap().permissions().mode() & 0o777,
                0o755
            );
            let options = VerifyOptions {
                require_publisher: Some(identity.public_key_hex()),
                require_signature: true,
                require_arch: Some("x86_64".into()),
            };
            assert_eq!(
                verify_bundle_with(&bundle, &options).unwrap().root_hash,
                manifest.root_hash
            );
            fs::write(&packaged, b"changed launcher bytes").unwrap();
            assert!(matches!(
                verify_bundle_with(&bundle, &options),
                Err(BundleError::SizeMismatch { .. } | BundleError::HashMismatch { .. })
            ));
        }

        phase an_entrypoint_runtime_bundle_holds_its_binary_and_no_loader_set;
        {
            use std::os::unix::fs::PermissionsExt;
            let work = tempfile::tempdir().unwrap();
            let binary = work.path().join("tilolang-process");
            fs::write(&binary, b"runtime binary linking the app runtime").unwrap();
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
            let identity = Identity::generate();
            let identity_path = work.path().join("identity.json");
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();
            let bundle = work.path().join("bundle");

            let manifest = build_binaries_bundle(
                &bundle,
                "0.1.0+tilolang",
                None,
                Some(&identity_path),
                std::slice::from_ref(&binary),
                &[],
            )
            .unwrap();
            let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
            assert_eq!(paths, ["bin/tilolang-process"]);
            assert!(!bundle.join("lib").exists());
            assert!(!bundle.join("etc").exists());
            let options = VerifyOptions {
                require_publisher: Some(identity.public_key_hex()),
                require_signature: true,
                require_arch: Some(host_arch().into()),
            };
            assert_eq!(
                verify_bundle_with(&bundle, &options).unwrap().root_hash,
                manifest.root_hash
            );
            fs::write(bundle.join("bin/tilolang-process"), b"another binary").unwrap();
            assert!(verify_bundle_with(&bundle, &options).is_err());

            assert!(matches!(
                build_binaries_bundle(&work.path().join("empty"), "0.1.0", None, None, &[], &[]),
                Err(BundleError::NoSources { .. })
            ));
        }

        phase a_universal_mac_runtime_holds_its_libraries_and_runs_only_where_it_has_code;
        {
            use std::os::unix::fs::PermissionsExt;
            let work = tempfile::tempdir().unwrap();
            let binary = work.path().join("tilolang-process");
            fs::write(&binary, b"universal runtime binary").unwrap();
            fs::set_permissions(&binary, fs::Permissions::from_mode(0o755)).unwrap();
            let libraries = work.path().join("gstreamer");
            fs::create_dir_all(libraries.join("lib")).unwrap();
            fs::create_dir_all(libraries.join("plugins")).unwrap();
            fs::write(libraries.join("lib/libgstreamer-1.0.0.dylib"), b"library").unwrap();
            fs::write(libraries.join("plugins/libgstplayback.dylib"), b"plugin").unwrap();
            let identity = Identity::generate();
            let identity_path = work.path().join("identity.json");
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();
            let bundle = work.path().join("bundle");

            let manifest = build_binaries_bundle(
                &bundle,
                "0.1.0+tilolang",
                Some("aarch64+x86_64"),
                Some(&identity_path),
                std::slice::from_ref(&binary),
                std::slice::from_ref(&libraries),
            )
            .unwrap();
            let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
            assert_eq!(
                paths,
                [
                    "bin/tilolang-process",
                    "lib/gstreamer/lib/libgstreamer-1.0.0.dylib",
                    "lib/gstreamer/plugins/libgstplayback.dylib",
                ]
            );
            for arch in ["aarch64", "x86_64"] {
                let options = VerifyOptions {
                    require_publisher: Some(identity.public_key_hex()),
                    require_signature: true,
                    require_arch: Some(arch.into()),
                };
                assert_eq!(
                    verify_bundle_with(&bundle, &options).unwrap().root_hash,
                    manifest.root_hash,
                    "a universal bundle runs on {arch}"
                );
            }
            // A machine whose architecture the binaries hold no code for is refused, and so is
            // a name that merely contains one the bundle holds.
            for host in ["riscv64", "aarch", "aarch64+x86_64"] {
                let options = VerifyOptions {
                    require_publisher: None,
                    require_signature: true,
                    require_arch: Some(host.into()),
                };
                assert!(
                    matches!(
                        verify_bundle_with(&bundle, &options),
                        Err(BundleError::ArchMismatch { .. })
                    ),
                    "{host} is refused"
                );
            }
            assert!(matches!(
                build_binaries_bundle(
                    &work.path().join("other"),
                    "0.1.0",
                    Some("aarch64+sparc"),
                    None,
                    std::slice::from_ref(&binary),
                    &[],
                ),
                Err(BundleError::UnsupportedArch(_))
            ));
        }

        phase binary_includes_refuse_redirected_non_executable_or_ambiguous_services;
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            let source = tempfile::tempdir().unwrap();
            let other = tempfile::tempdir().unwrap();
            let out = tempfile::tempdir().unwrap();
            let launcher = source.path().join("tilo-launcher");
            fs::write(&launcher, b"launcher").unwrap();
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o644)).unwrap();
            let include = |bins: &[PathBuf]| copy_binaries(out.path(), bins, &mut Vec::new());
            assert!(matches!(
                include(std::slice::from_ref(&launcher)),
                Err(BundleError::IncludeInvalidBinary { .. })
            ));
            fs::set_permissions(&launcher, fs::Permissions::from_mode(0o755)).unwrap();
            let redirected = source.path().join("redirected-launcher");
            symlink(&launcher, &redirected).unwrap();
            assert!(matches!(
                include(&[redirected]),
                Err(BundleError::IncludeInvalidBinary { .. })
            ));
            // A Windows program's library is loaded from beside it, and carries no mode to say so.
            let library = source.path().join("FLAC-8.dll");
            fs::write(&library, b"a Windows library").unwrap();
            fs::set_permissions(&library, fs::Permissions::from_mode(0o644)).unwrap();
            assert!(
                include(std::slice::from_ref(&library)).is_ok(),
                "a Windows library is carried in bin/ beside its program"
            );
            fs::remove_file(out.path().join("bin/FLAC-8.dll")).unwrap();
            let second = other.path().join("tilo-launcher");
            fs::write(&second, b"different compiler output").unwrap();
            fs::set_permissions(&second, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(matches!(
                include(&[launcher.clone(), second]),
                Err(BundleError::IncludeDuplicateBinary { .. })
            ));
            assert!(
                include(&[launcher.clone(), launcher]).is_ok(),
                "same source is copied once"
            );
            // A runtime host larger than 64 MiB is taken; one past the bound is
            // refused with its size. Sparse files: no bytes are written.
            let host = source.path().join("tilolang-process");
            fs::File::create(&host).unwrap().set_len(117 << 20).unwrap();
            fs::set_permissions(&host, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(include(std::slice::from_ref(&host)).is_ok());
            let oversized = other.path().join("oversized");
            fs::File::create(&oversized)
                .unwrap()
                .set_len(MAX_INCLUDED_BINARY_BYTES + 1)
                .unwrap();
            fs::set_permissions(&oversized, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(matches!(
                include(&[oversized]),
                Err(BundleError::IncludeBinaryTooLarge { bytes, .. })
                    if bytes == MAX_INCLUDED_BINARY_BYTES + 1
            ));
        }
    }

    fn payload_paths(manifest: &BundleManifest) -> Vec<&str> {
        manifest.files.iter().map(|f| f.path.as_str()).collect()
    }

    tilo_test_env::scenario! {
        fn build_produces_deterministic_verifiable_bundles_per_layout;

        phase sdk_font_catalog_is_signed_and_corruption_does_not_change_a_retained_sdk;
        {
            let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
            let work = tempfile::tempdir().unwrap();
            let fonts = work.path().join("fonts");
            let prepared = std::process::Command::new("python3")
                // Isolated, as the CI helpers in `tools/ci` are run: without it Python lists the
                // script's directory, so this test would read every file in `tools/` and rerun when
                // any of them changes. The tool imports nothing of its own.
                .arg("-I")
                .arg(repo.join("tools/font-catalog.py"))
                .arg("prepare")
                .arg(repo.join("crates/ui/ui-core/assets/fonts"))
                .arg(&fonts)
                .args(["--scope", "product"])
                .output_locked()
                .unwrap();
            assert!(
                prepared.status.success(),
                "{}",
                String::from_utf8_lossy(&prepared.stderr)
            );
            let identity = Identity::generate();
            let identity_path = work.path().join("identity.json");
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();
            let bundles = work.path().join("bundles");
            let includes = [fonts];
            let options = BuildOptions {
                identity: Some(&identity_path),
                extra_libs: &includes,
                ..Default::default()
            };
            let (_, held) = build_abi_bundle(&bundles, "held", &options).unwrap();
            let (_, current) = build_abi_bundle(&bundles, "current", &options).unwrap();
            let verification = VerifyOptions {
                require_publisher: Some(identity.public_key_hex()),
                require_signature: true,
                require_arch: None,
            };
            let manifest = verify_bundle_with(&current, &verification).unwrap();
            assert!(
                manifest
                    .files
                    .iter()
                    .any(|file| file.path == "lib/fonts/manifest.toml")
            );
            let original = fs::read(held.join("lib/fonts/NotoSansMath-Regular.ttf")).unwrap();
            let changed = current.join("lib/fonts/NotoSansMath-Regular.ttf");
            let mut bytes = fs::read(&changed).unwrap();
            bytes[0] ^= 1;
            fs::write(changed, bytes).unwrap();
            assert!(verify_bundle_with(&current, &verification).is_err());
            verify_bundle_with(&held, &verification).unwrap();
            assert_eq!(
                fs::read(held.join("lib/fonts/NotoSansMath-Regular.ttf")).unwrap(),
                original
            );
        }

        phase an_abi_bundle_is_named_by_its_payload_and_cannot_claim_another_build;
        {
            // phase: the_version_carries_the_payload_digest
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let libs = tempfile::tempdir().unwrap();
            let dylib = libs.path().join("libruntime_dylib.so");
            std::fs::write(&dylib, b"runtime build one").unwrap();
            let root = tempfile::tempdir().unwrap();
            let build = |extra: &[PathBuf]| {
                build_abi_bundle(
                    root.path(),
                    "2026.07",
                    &BuildOptions {
                        from: Some(host.path()),
                        arch: Some("x86_64"),
                        identity: None,
                        extra_libs: extra,
                        extra_bins: &[],
                    },
                )
                .expect("build")
            };
            let (first, first_dir) = build(std::slice::from_ref(&dylib));
            let (release, digest) = split_abi_version(&first.version).expect("abi version");
            assert_eq!(release, "2026.07");
            assert_eq!(digest, abi_digest(&first.root_hash));
            assert_eq!(digest.len(), ABI_DIGEST_HEX_LEN);
            assert_eq!(first_dir, root.path().join(&first.version));
            verify_bundle(&first_dir).expect("verify");

            // phase: rebuilding_the_same_bytes_names_the_same_build
            let (again, _) = build(std::slice::from_ref(&dylib));
            assert_eq!(again.version, first.version);

            // phase: a_different_dylib_is_a_different_runtime
            std::fs::write(&dylib, b"runtime build two").unwrap();
            let (second, second_dir) = build(std::slice::from_ref(&dylib));
            assert_ne!(second.version, first.version);
            assert!(first_dir.exists() && second_dir.exists());

            // phase: a_bundle_claiming_another_builds_digest_is_refused
            let text = std::fs::read_to_string(second_dir.join(BUNDLE_MANIFEST_FILENAME)).unwrap();
            let forged = text.replace(&second.version, &first.version);
            std::fs::write(second_dir.join(BUNDLE_MANIFEST_FILENAME), forged).unwrap();
            assert!(matches!(
                verify_bundle(&second_dir),
                Err(BundleError::AbiDigestMismatch { .. })
            ));

            // phase: a_release_must_be_one_path_component
            for bad in ["", "2026/07", "2026.07+native.00", ".hidden"] {
                assert!(matches!(
                    build_abi_bundle(root.path(), bad, &BuildOptions::default()),
                    Err(BundleError::InvalidRelease(_))
                ));
            }
        }

        phase source_date_epoch_controls_produced_at;
        {
            assert_eq!(produced_at_from(Ok("123456".into())).unwrap(), 123_456);
            assert!(matches!(
                produced_at_from(Ok("not-a-timestamp".into())),
                Err(BundleError::InvalidSourceDateEpoch(_))
            ));
        }

        phase unsupported_arch_errors;

        {
            let host = tempfile::tempdir().unwrap();
            let out = tempfile::tempdir().unwrap();
            let err = build_bundle_with(
                out.path(),
                "1",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("mips64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap_err();
            assert!(matches!(err, BundleError::UnsupportedArch(_)));
        }

        phase build_fails_when_no_sources_resolve;
        {
            let host = tempfile::tempdir().unwrap();
            let out = tempfile::tempdir().unwrap();
            let err = build_bundle_with(
                out.path(),
                "0.0.1",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap_err();
            assert!(matches!(err, BundleError::NoSources { .. }));
        }

        phase extra_libs_land_at_lib_root_and_are_hashed_and_verify;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());

            let extras_dir = tempfile::tempdir().unwrap();
            let libstd = extras_dir.path().join("libstd-deadbeef.so");
            let libruntime = extras_dir.path().join("libruntime_dylib.so");
            fs::write(&libstd, b"fake libstd bytes").unwrap();
            fs::write(&libruntime, b"fake libruntime bytes").unwrap();

            let out = tempfile::tempdir().unwrap();
            let manifest = build_bundle_with(
                out.path(),
                "thin-1",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[libstd, libruntime],
                    extra_bins: &[],
                },
            )
            .expect("build with extras");

            assert!(out.path().join("lib/libstd-deadbeef.so").exists());
            assert!(out.path().join("lib/libruntime_dylib.so").exists());

            let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
            assert!(paths.contains(&"lib/libstd-deadbeef.so"), "{paths:?}");
            assert!(paths.contains(&"lib/libruntime_dylib.so"), "{paths:?}");

            verify_bundle(out.path()).expect("verify with extras");
        }

        phase an_included_directory_keeps_its_tree;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let engine = tempfile::tempdir().unwrap();
            let engine_dir = engine.path().join("chromium");
            std::fs::create_dir_all(engine_dir.join("locales")).unwrap();
            std::fs::write(engine_dir.join("tilo-chromium-host"), b"host").unwrap();
            std::fs::write(engine_dir.join("locales/en-US.pak"), b"pak").unwrap();
            let out = tempfile::tempdir().unwrap();
            let manifest = build_bundle_with(
                out.path(),
                "2026.10.0-engine",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: std::slice::from_ref(&engine_dir),
                    extra_bins: &[],
                },
            )
            .expect("build with a directory");
            let paths: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
            assert!(
                paths.contains(&"lib/chromium/tilo-chromium-host"),
                "{paths:?}"
            );
            assert!(
                paths.contains(&"lib/chromium/locales/en-US.pak"),
                "{paths:?}"
            );
            verify_bundle(out.path()).expect("verify with a directory");

            #[cfg(unix)]
            {
                std::os::unix::fs::symlink("tilo-chromium-host", engine_dir.join("link")).unwrap();
                let out = tempfile::tempdir().unwrap();
                let err = build_bundle_with(
                    out.path(),
                    "2026.10.0-engine",
                    &BuildOptions {
                        from: Some(host.path()),
                        arch: Some("x86_64"),
                        identity: None,
                        extra_libs: std::slice::from_ref(&engine_dir),
                        extra_bins: &[],
                    },
                )
                .unwrap_err();
                assert!(matches!(err, BundleError::IncludeSpecialFile { .. }));
            }
        }

        phase missing_extra_lib_is_an_error;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let out = tempfile::tempdir().unwrap();
            let missing = out.path().join("does-not-exist.so");
            let err = build_bundle_with(
                out.path(),
                "thin-1",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[missing],
                    extra_bins: &[],
                },
            )
            .unwrap_err();
            assert!(matches!(err, BundleError::IncludeMissing { .. }));
        }

        phase repeated_extra_inputs_build_one_signed_abi_payload;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let identity = Identity::generate();
            let identity_path = host.path().join("identity.json");
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();
            let libstd = host.path().join("libstd-fixture.so");
            let libruntime = host.path().join("libruntime_dylib.so");
            fs::write(&libstd, b"Rust standard library fixture").unwrap();
            fs::write(&libruntime, b"Tilo runtime fixture").unwrap();
            let unique = tempfile::tempdir().unwrap();
            let repeated = tempfile::tempdir().unwrap();
            let opts = BuildOptions {
                from: Some(host.path()),
                arch: Some("x86_64"),
                identity: Some(&identity_path),
                extra_libs: &[libstd.clone(), libruntime.clone()],
                extra_bins: &[],
            };
            let (expected, _) = build_abi_bundle(unique.path(), "2026.07", &opts).unwrap();
            let (actual, root) = build_abi_bundle(
                repeated.path(),
                "2026.07",
                &BuildOptions {
                    extra_libs: &[libruntime.clone(), libstd.clone(), libstd, libruntime],
                    ..opts
                },
            )
            .unwrap();
            verify_bundle_with(
                &root,
                &VerifyOptions {
                    require_publisher: Some(identity.public_key_hex()),
                    require_signature: true,
                    require_arch: Some("x86_64".to_string()),
                },
            )
            .expect("repeated source inputs still produce a valid signed bundle");
            assert_eq!(actual.version, expected.version);
            assert_eq!(actual.root_hash, expected.root_hash);
            assert_eq!(actual.files.len(), expected.files.len());
        }

        phase a_library_in_the_loader_set_and_the_includes_is_signed_once;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let runtime = host.path().join("libruntime_dylib.so");
            fs::write(&runtime, b"Tilo runtime fixture").unwrap();
            let closure = [
                runtime,
                host.path().join("lib64/libc.so.6"),
                host.path().join("lib64/ld-linux-x86-64.so.2"),
            ];
            let out = tempfile::tempdir().unwrap();
            let manifest = build_bundle_with(
                out.path(),
                "2026.07",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &closure,
                    extra_bins: &[],
                },
            )
            .unwrap();
            assert_eq!(
                payload_paths(&manifest),
                [
                    "lib/ld-linux-x86-64.so.2",
                    "lib/lib64/ld-linux-x86-64.so.2",
                    "lib/lib64/libm.so.6",
                    "lib/libc.so.6",
                    "lib/libruntime_dylib.so",
                ]
            );
            assert_eq!(
                fs::read(out.path().join("lib/libc.so.6")).unwrap(),
                b"fake contents of lib64/libc.so.6"
            );
            verify_bundle(out.path()).expect("the deduplicated bundle verifies");

            let host = tempfile::tempdir().unwrap();
            fake_aarch64_fedora_host(host.path());
            let usr = host.path().join("usr/lib64");
            fs::create_dir_all(&usr).unwrap();
            fs::copy(host.path().join("lib64/libc.so.6"), usr.join("libc.so.6")).unwrap();
            let closure = [
                host.path().join("lib64/libc.so.6"),
                host.path().join("lib/ld-linux-aarch64.so.1"),
            ];
            let out = tempfile::tempdir().unwrap();
            let manifest = build_bundle_with(
                out.path(),
                "1",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("aarch64"),
                    identity: None,
                    extra_libs: &closure,
                    extra_bins: &[],
                },
            )
            .unwrap();
            assert_eq!(
                payload_paths(&manifest),
                [
                    "lib/ld-linux-aarch64.so.1",
                    "lib/lib/ld-linux-aarch64.so.1",
                    "lib/lib64/libgcc_s.so.1",
                    "lib/lib64/libm.so.6",
                    "lib/libc.so.6",
                ]
            );
            verify_bundle(out.path()).expect("the deduplicated bundle verifies");
        }

        phase a_loader_set_library_and_an_include_of_its_name_must_be_the_same_bytes;
        {
            for name in ["libc.so.6", "ld-linux-x86-64.so.2"] {
                let host = tempfile::tempdir().unwrap();
                fake_x86_64_host(host.path());
                let other = tempfile::tempdir().unwrap();
                let include = other.path().join(name);
                fs::write(&include, b"another glibc build").unwrap();
                let out = tempfile::tempdir().unwrap();
                let error = build_bundle_with(
                    out.path(),
                    "2026.07",
                    &BuildOptions {
                        from: Some(host.path()),
                        arch: Some("x86_64"),
                        identity: None,
                        extra_libs: std::slice::from_ref(&include),
                        extra_bins: &[],
                    },
                )
                .unwrap_err();
                assert!(
                    matches!(&error, BundleError::IncludeConflict { name: named, .. } if named == name),
                    "{name}: {error}"
                );
            }
        }
    }

    fn fake_x86_64_host(root: &Path) {
        for rel in [
            "lib64/ld-linux-x86-64.so.2",
            "lib64/libc.so.6",
            "lib64/libm.so.6",
        ] {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, format!("fake contents of {rel}")).unwrap();
        }
    }

    fn fake_aarch64_fedora_host(root: &Path) {
        for rel in [
            "lib/ld-linux-aarch64.so.1",
            "lib64/libc.so.6",
            "lib64/libm.so.6",
            "lib64/libgcc_s.so.1",
        ] {
            let p = root.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, format!("fake contents of {rel}")).unwrap();
        }
    }

    tilo_test_env::scenario! {
        fn verify_rejects_modified_unlisted_and_malformed_payloads;

        phase verify_detects_unlisted_file;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let out = tempfile::tempdir().unwrap();
            build_bundle_with(
                out.path(),
                "2026.07",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();
            fs::write(out.path().join("lib/lib64/extra.so"), b"surprise").unwrap();
            let err = verify_bundle(out.path()).unwrap_err();
            assert!(matches!(err, BundleError::FileUnlisted { .. }));
        }

        phase metadata_verify_checks_shape_but_deliberately_not_content;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let identity_path = host.path().join("identity.json");
            fs::write(&identity_path, Identity::generate().to_json_bytes()).unwrap();
            let out = tempfile::tempdir().unwrap();
            let manifest = build_bundle_with(
                out.path(),
                "system-fast-path",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: Some(&identity_path),
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();
            let opts = VerifyOptions {
                require_signature: true,
                ..VerifyOptions::default()
            };
            verify_bundle_metadata_with(out.path(), &opts).expect("untouched metadata verifies");

            let payload = out.path().join(&manifest.files[0].path);
            let mut same_size = fs::read(&payload).unwrap();
            same_size[0] ^= 1;
            fs::write(&payload, &same_size).unwrap();
            verify_bundle_metadata_with(out.path(), &opts)
                .expect("caller-owned immutability is what protects equal-sized content");
            assert!(matches!(
                verify_bundle_with(out.path(), &opts),
                Err(BundleError::HashMismatch { .. })
            ));

            fs::write(&payload, [same_size, vec![0]].concat()).unwrap();
            assert!(matches!(
                verify_bundle_metadata_with(out.path(), &opts),
                Err(BundleError::SizeMismatch { .. })
            ));
        }

        phase verify_rejects_traversal_and_duplicate_manifest_paths;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let out = tempfile::tempdir().unwrap();
            let mut manifest = build_bundle_with(
                out.path(),
                "malformed-paths",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();
            manifest.files[0].path = "../outside".to_string();
            fs::write(
                out.path().join(BUNDLE_MANIFEST_FILENAME),
                toml::to_string_pretty(&manifest).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                verify_bundle(out.path()),
                Err(BundleError::InvalidPayloadPath { .. })
            ));

            let mut manifest = build_bundle_with(
                out.path(),
                "duplicate-paths",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();
            manifest.files.push(manifest.files[0].clone());
            fs::write(
                out.path().join(BUNDLE_MANIFEST_FILENAME),
                toml::to_string_pretty(&manifest).unwrap(),
            )
            .unwrap();
            assert!(matches!(
                verify_bundle(out.path()),
                Err(BundleError::InvalidPayloadPath { .. })
            ));
        }
    }

    tilo_test_env::scenario! {
        fn bundle_signatures_bind_the_publisher_and_domain;

        phase verify_refuses_tampered_signature;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let identity_path = host.path().join("identity.json");
            let identity = Identity::generate();
            fs::write(&identity_path, identity.to_json_bytes()).unwrap();

            let out = tempfile::tempdir().unwrap();
            build_bundle_with(
                out.path(),
                "signed",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: Some(&identity_path),
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();

            let bundle_toml = out.path().join(BUNDLE_MANIFEST_FILENAME);
            let text = fs::read_to_string(&bundle_toml).unwrap();
            let mut manifest: BundleManifest = toml::from_str(&text).unwrap();
            let sig = manifest.signature_hex.as_mut().unwrap();
            let bytes: &mut [u8] = unsafe { sig.as_bytes_mut() };
            bytes[0] = if bytes[0] == b'0' { b'1' } else { b'0' };
            fs::write(&bundle_toml, toml::to_string_pretty(&manifest).unwrap()).unwrap();

            let err = verify_bundle(out.path()).unwrap_err();
            assert!(matches!(err, BundleError::BadSignature));
        }

        phase require_signature_refuses_unsigned_bundle;
        {
            let host = tempfile::tempdir().unwrap();
            fake_x86_64_host(host.path());
            let out = tempfile::tempdir().unwrap();
            build_bundle_with(
                out.path(),
                "unsigned",
                &BuildOptions {
                    from: Some(host.path()),
                    arch: Some("x86_64"),
                    identity: None,
                    extra_libs: &[],
                    extra_bins: &[],
                },
            )
            .unwrap();
            let err = verify_bundle_with(
                out.path(),
                &VerifyOptions {
                    require_signature: true,
                    ..VerifyOptions::default()
                },
            )
            .unwrap_err();
            assert!(matches!(err, BundleError::NotSigned));
        }

        phase signing_preimage_is_domain_separated;
        {
            let a = signing_preimage("v1", "aa");
            let b = signing_preimage("v2", "aa");
            let c = signing_preimage("v1", "bb");
            assert_ne!(a, b);
            assert_ne!(a, c);
            let hasher_bare = {
                let mut h = blake3::Hasher::new();
                h.update(b"v1");
                h.update(b"aa");
                *h.finalize().as_bytes()
            };
            assert_ne!(a, hasher_bare);
        }
    }

    #[cfg(unix)]
    #[test]
    fn verify_rejects_non_regular_payload_entries() {
        use std::os::unix::fs::symlink;

        let host = tempfile::tempdir().unwrap();
        fake_x86_64_host(host.path());
        let out = tempfile::tempdir().unwrap();
        let mut manifest = build_bundle_with(
            out.path(),
            "plain-files-only",
            &BuildOptions {
                from: Some(host.path()),
                arch: Some("x86_64"),
                identity: None,
                extra_libs: &[],
                extra_bins: &[],
            },
        )
        .unwrap();
        symlink("lib/lib64/libc.so.6", out.path().join("unexpected-link")).unwrap();
        assert!(matches!(
            verify_bundle(out.path()),
            Err(BundleError::FileUnlisted { path }) if path == "unexpected-link"
        ));

        let digests = digest_file(&out.path().join("unexpected-link"), false).unwrap();
        manifest.files.push(BundleFile {
            path: "unexpected-link".to_string(),
            hash: digests.blake3,
            size: digests.size,
            verity: None,
        });
        manifest.files.sort_by(|a, b| a.path.cmp(&b.path));
        manifest.root_hash = compute_root_hash(&manifest.files);
        fs::write(
            out.path().join(BUNDLE_MANIFEST_FILENAME),
            toml::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        assert!(matches!(
            verify_bundle(out.path()),
            Err(BundleError::NonRegularFile { path }) if path == "unexpected-link"
        ));
    }

    tilo_test_env::scenario! {
        fn the_bundle_root_is_the_device_store;

        phase default_bundle_path_is_the_device_stores_runtimes;
        // A runtime is installed once per device, under the store its daemon and every person's
        // session read: `runtimes/<version>` below the device's data directory.
        {
            let mut env = tilo_test_env::ScopedEnv::new();
            env.remove(RUNTIME_DIR_ENV)
                .remove(tilo_paths::APPS_DATA_DIR_ENV)
                .set("XDG_DATA_HOME", "/dev/person/data");
            assert_eq!(
                default_bundle_path("v").expect("a device data directory"),
                Path::new("/dev/person/data/tilo-apps/runtimes/v"),
            );
            env.set(tilo_paths::APPS_DATA_DIR_ENV, "/dev/store");
            assert_eq!(
                default_bundle_path("v").expect("the named store"),
                Path::new("/dev/store/runtimes/v"),
            );
        }

        phase a_bundle_in_the_device_store_resolves_and_one_in_a_persons_data_dir_does_not;
        // The store the daemon reads is the device's; the per-person directory a runtime used to
        // be installed in is not a place a launch looks any more.
        {
            let device = tempfile::tempdir().expect("device store");
            let person = tempfile::tempdir().expect("person data");
            let version = "2026.07+native.device";
            let installed = device.path().join("runtimes").join(version);
            fs::create_dir_all(&installed).unwrap();
            fs::write(installed.join(BUNDLE_MANIFEST_FILENAME), "").unwrap();
            let old = person.path().join("tilo-runtime").join(version);
            fs::create_dir_all(&old).unwrap();
            fs::write(old.join(BUNDLE_MANIFEST_FILENAME), "").unwrap();
            let mut env = tilo_test_env::ScopedEnv::new();
            env.remove(RUNTIME_DIR_ENV)
                .set(tilo_paths::APPS_DATA_DIR_ENV, device.path())
                .set("XDG_DATA_HOME", person.path());
            assert_eq!(resolve_bundle_path(version), Some(installed));
            env.remove(tilo_paths::APPS_DATA_DIR_ENV);
            assert_eq!(
                resolve_bundle_path(version),
                None,
                "a bundle in a person's private data directory is not one a launch reads",
            );
        }

        phase the_env_override_names_the_bundle_root;
        // A session that repoints `XDG_DATA_HOME` for its own documents must
        // still reach the machine's runtime bundles, or every app in that
        // session fails to launch on a missing bundle.
        {
            let shared = tempfile::tempdir().expect("tempdir");
            let resolved = {
                let mut env = tilo_test_env::ScopedEnv::new();
                env.set(tilo_paths::APPS_DATA_DIR_ENV, "/nonexistent/device/store")
                    .set(RUNTIME_DIR_ENV, shared.path());
                default_bundle_path("2026.07")
            };
            assert_eq!(
                resolved.expect("the override needs no data dir"),
                shared.path().join("2026.07"),
                "the override must win over the device's store",
            );
        }

        phase an_empty_override_falls_back_to_the_device_store;
        // An empty value is not a path — treating it as one resolves to
        // `/<version>` (nowhere), turning a stray `TILO_RUNTIME_BUNDLE_DIR=`
        // into "no app on this machine launches".
        {
            let resolved = {
                let mut env = tilo_test_env::ScopedEnv::new();
                env.remove(tilo_paths::APPS_DATA_DIR_ENV)
                    .set("XDG_DATA_HOME", "/dev/person/data")
                    .set(RUNTIME_DIR_ENV, "");
                default_bundle_path("v")
            };
            assert_eq!(
                resolved.expect("a device data directory"),
                Path::new("/dev/person/data/tilo-apps/runtimes/v"),
                "an empty override is no root",
            );
        }
    }

    #[test]
    fn a_host_carries_exact_builds_and_never_answers_for_a_bare_name() {
        let release_only = "tilo-runtime/2026.07".to_owned();
        assert_eq!(
            carry_in_host([release_only.clone()]),
            Err(CarriedError::Inexact(release_only)),
            "a release alone is no build a host can say it carries"
        );
        let tilo = format!(
            "tilo-runtime/2026.07+native.{}",
            "0123456789abcdef".repeat(2)
        );
        carry_in_host([tilo.clone(), "tilolang/0.1.0+tilolang".to_owned()]).unwrap();
        assert_eq!(
            carried("tilo-runtime/2026.07"),
            Some(tilo.as_str()),
            "an app that names a release runs on the host's build of it"
        );
        assert_eq!(
            carried("tilolang/0.1.0+tilolang"),
            Some("tilolang/0.1.0+tilolang")
        );
        for other in [
            "tilo-runtime/2027.01",
            "tilo-runtime/2026.07+native.ffffffffffffffffffffffffffffffff",
            "tilolang/0.2.0+tilolang",
        ] {
            assert_eq!(
                carried(other),
                None,
                "{other} is no build this host carries"
            );
        }
        assert_eq!(carry_in_host([]), Err(CarriedError::AlreadyDeclared));
    }

    // A thin language runtime names the Tilo runtime build it links, pairs with that build alone,
    // and a host that carries the language runtime itself runs it whichever build it names.
    #[test]
    fn a_linked_language_runtime_names_and_pairs_with_its_tilo_build() {
        let digest = "8ac1f1e89129ad41f063dc02933bbb79";
        let tilo = format!("tilo-runtime/2026.07+native.{digest}");
        let language = "tilolang/0.1.0+tilolang.71e1bfd177f20945";
        let linked = linked_for(language, &tilo);
        assert_eq!(linked, format!("{language}.8ac1f1e89129ad41"));
        assert!(
            linked.split_once('/').unwrap().1.len() <= 64,
            "the version stays a runtime version's length"
        );
        assert_eq!(linked_build(&linked), Some("8ac1f1e89129ad41"));
        assert_eq!(
            linked_build(language),
            None,
            "a language runtime keyed by its library alone"
        );
        assert_eq!(
            linked_for(language, "tilo-runtime/2026.07"),
            language,
            "built against a release, it names no build"
        );

        assert_eq!(link_refusal(&linked, &tilo), None);
        let other = "tilo-runtime/2026.07+native.d27279a4000000000000000000000000";
        assert!(
            link_refusal(&linked, other)
                .is_some_and(|why| why.contains("another Tilo runtime build")),
            "a build linked against another is refused by name"
        );
        assert!(
            link_refusal(language, &tilo)
                .is_some_and(|why| why.contains("names no Tilo runtime build")),
            "one that names no build cannot be known to load an exact build's libraries"
        );
        assert_eq!(
            link_refusal(language, "tilo-runtime/2026.07"),
            None,
            "a development runtime names a release"
        );

        assert!(
            satisfies(language, &linked),
            "a carried build runs where it is carried"
        );
        assert!(!satisfies(
            "tilolang/0.1.0+tilolang.ffffffffffffffff",
            &linked
        ));
    }
}
