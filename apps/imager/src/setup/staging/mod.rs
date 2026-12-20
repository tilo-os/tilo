//! Host-side staging for a USB-free Full Tilo install: the unprivileged UI probes and
//! plans, and only the elevated helper mutates disks or firmware, revalidating the plan
//! against a fresh probe first.

#[cfg(feature = "installation")]
pub(crate) mod capacity_probe;
pub mod cli;
pub mod handoff;
pub mod helper;
pub mod probe;
pub mod record;

#[cfg(all(test, feature = "installation"))]
pub(crate) mod fake;

pub const DEFAULT_TARGET_BYTES: u64 = 64 << 30;
#[cfg(feature = "installation")]
pub(crate) const PROVISIONAL_STAGING_ESP_BYTES: u64 = 2 << 30;
#[cfg(feature = "installation")]
pub(crate) const PROVISIONAL_STAGING_ROOT_BYTES: u64 = 40 << 30;

/// Both disk review and the staging helper must plan for the partitions
/// in the host's bundle, even when its compressed download is much smaller.
#[cfg(feature = "installation")]
pub(crate) fn planning_requirements(target_bytes: u64) -> crate::backend::plan::Requirements {
    use super::internal_bundle::BundleFacts;
    static BUNDLE: std::sync::OnceLock<Option<BundleFacts>> = std::sync::OnceLock::new();
    let bundle = BUNDLE.get_or_init(|| {
        let releases = crate::release::bundled_internal_releases().ok()?;
        let [release] = releases.as_slice() else {
            return None;
        };
        let manifest = release.embedded_manifest()?;
        let verified = release.verify_manifest(manifest).ok()?;
        Some(BundleFacts::from(&verified))
    });
    match bundle {
        Some(facts) => facts.requirements(target_bytes),
        // Media-only builds can still preview a layout without a release.
        None => crate::backend::plan::Requirements {
            staging_esp_bytes: PROVISIONAL_STAGING_ESP_BYTES,
            staging_root_bytes: PROVISIONAL_STAGING_ROOT_BYTES,
            target_bytes,
        },
    }
}

pub const STAGING_ESP_NAME: &str = "Tilo installer boot";
pub const STAGING_ROOT_NAME: &str = "Tilo installer";
pub const ESP_STATE_DIR: &str = "/EFI/tilo-staging";
pub const ESP_RECORD_FILE: &str = "record.json";
