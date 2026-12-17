//! The exact signed package this host launches, its publisher one the workspace it runs in still
//! trusts: the launcher refuses any other package.
use super::Apps;
use app_catalogue::apps::InstalledApp;

pub(super) struct OriginalLaunch {
    pub(super) package_hash: String,
    /// The installed package itself, whose signed record a window's files are read through.
    #[cfg(target_os = "linux")]
    pub(super) installed: package_store::registry::InstalledPackage,
}

impl Apps {
    /// `app`'s signed package, as it may launch in `workspace`.
    ///
    /// # Errors
    /// The installation changed, or `workspace` refuses its publisher or is not loaded yet.
    pub(super) fn original_launch(
        &self,
        app: &InstalledApp,
        workspace: &str,
    ) -> Result<OriginalLaunch, String> {
        let refuse = |why| {
            format!(
                "refusing to launch {}: original signed package: {why}",
                app.app_id
            )
        };
        let installed = self
            .catalog
            .as_ref()
            .ok_or_else(|| refuse("no app store".to_owned()))?
            .list()
            .map_err(|error| refuse(error.to_string()))?
            .into_iter()
            .find(|package| {
                let matches_identity = package.id == app.app_id.as_str();
                matches_identity
                    && package.manifest_path == app.manifest_path
                    && package.payload_root == app.payload_root
            })
            .ok_or_else(|| refuse("installation changed".to_owned()))?;
        let record = package_store::integrity::read_record(
            &package_store::integrity::record_dir(&installed),
            &installed.id,
            &installed.package_id_hex,
        )
        .map_err(|error| refuse(error.to_string()))?;
        if let Some(key) = self
            .refused_publishers(workspace)?
            .find(&record.root.publisher_identity)
        {
            return Err(crate::i18n::t_args(
                "apps-publisher-revoked",
                &[
                    ("app", app.display_name.as_str().into()),
                    ("reason", key.reason.as_str().into()),
                ],
            ));
        }
        if std::fs::read(&app.manifest_path).map_err(|error| refuse(error.to_string()))?
            != record.manifest_bytes
        {
            return Err(refuse("manifest changed".to_owned()));
        }
        let source = std::str::from_utf8(&record.manifest_bytes)
            .map_err(|error| refuse(error.to_string()))?;
        let manifest = tilo_app_package::manifest::Manifest::from_toml_str(source)
            .map_err(|error| refuse(error.to_string()))?;
        if manifest.package.id != app.app_id.as_str() {
            return Err(refuse("package identity changed".to_owned()));
        }
        Ok(OriginalLaunch {
            #[cfg(not(target_os = "linux"))]
            package_hash: installed.package_id_hex,
            #[cfg(target_os = "linux")]
            package_hash: installed.package_id_hex.clone(),
            #[cfg(target_os = "linux")]
            installed,
        })
    }
}
