//! The installation a launch runs, verified on every launch: its files, its signed
//! record and its publisher, not revoked.

use std::path::Path;

use super::{LaunchError, ManifestView};

pub(crate) fn verified_launch_installation(
    installed: &package_store::InstalledPackage,
    manifest_path: &Path,
    payload_root: &Path,
    expected: &str,
) -> Result<ManifestView, LaunchError> {
    // Read on every launch, as `tilo-install run` does: a publisher the workspace
    // revoked after install must not keep launching from the shell.
    let revoked = workspace_revocations();
    verified_launch_publisher_against(installed, manifest_path, payload_root, expected, &revoked)
        .map(|(manifest, _)| manifest)
}

pub(crate) fn verified_launch_publisher_against(
    installed: &package_store::InstalledPackage,
    manifest_path: &Path,
    payload_root: &Path,
    expected: &str,
    revoked: &tilo_app_package::RevocationList,
) -> Result<(ManifestView, [u8; 32]), LaunchError> {
    // Name the fact that changed: a launch is refused by the installation this device holds, and
    // which of its fields differs is what says why.
    let path = |path: &Path| path.display().to_string();
    if installed.package_id_hex != expected {
        return Err(LaunchError::InvalidServiceLaunch(format!(
            "the signed package root changed: the launch was decided for {expected}, this device \
             holds {}",
            installed.package_id_hex
        )));
    }
    if installed.manifest_path != manifest_path {
        return Err(LaunchError::InvalidServiceLaunch(format!(
            "the manifest changed: the launch names {}, this device holds {}",
            path(manifest_path),
            path(&installed.manifest_path)
        )));
    }
    if installed.payload_root != payload_root {
        return Err(LaunchError::InvalidServiceLaunch(format!(
            "the payload changed: the launch names {}, this device holds {}",
            path(payload_root),
            path(&installed.payload_root)
        )));
    }
    // Every start proves the payload; the bytes an earlier start proved, unchanged on disk since,
    // are not read again.
    let records = runtime_bundle::record::directory();
    let report =
        package_store::integrity::verify_recorded(installed, payload_root, records.as_deref())
            .map_err(|error| {
                LaunchError::InvalidServiceLaunch(format!(
                    "the payload cannot be read to verify it: {error}"
                ))
            })?;
    if !report.is_intact() {
        return Err(LaunchError::InvalidServiceLaunch(
            "the payload is not the one the package was signed with".into(),
        ));
    }
    let record = package_store::integrity::read_record(
        &package_store::integrity::record_dir(installed),
        &installed.id,
        expected,
    )
    .map_err(|error| {
        LaunchError::InvalidServiceLaunch(format!("its signed record cannot be read: {error}"))
    })?;
    if let Some(entry) = revoked.find(&record.root.publisher_identity) {
        return Err(LaunchError::InvalidServiceLaunch(format!(
            "the package's publisher key is revoked ({})",
            entry.reason
        )));
    }
    let source = std::str::from_utf8(&record.manifest_bytes).map_err(|error| {
        LaunchError::InvalidServiceLaunch(format!("its signed manifest is not text: {error}"))
    })?;
    let manifest: ManifestView = toml::from_str(source).map_err(|error| {
        LaunchError::InvalidServiceLaunch(format!("its signed manifest cannot be read: {error}"))
    })?;
    if manifest.package_id != installed.id {
        return Err(LaunchError::InvalidServiceLaunch(format!(
            "its signed manifest names `{}`, not the `{}` it is installed as",
            manifest.package_id, installed.id
        )));
    }
    Ok((manifest, record.root.publisher_identity))
}

/// The publisher keys the workspace refuses, as its trust reading answers
/// them: none when no desktop session answers, which refuses nothing beyond
/// the package's own signature.
fn workspace_revocations() -> tilo_app_package::RevocationList {
    tilo_app_package::RevocationList {
        revoked: tilo_control::packages::trust()
            .1
            .into_iter()
            .map(|key| tilo_app_package::RevokedKey {
                pubkey_hex: key.pubkey_hex,
                reason: key.reason,
            })
            .collect(),
    }
}
