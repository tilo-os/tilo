//! What this device attests about a connection program it starts for the person who holds the
//! app's connection: the package it runs from by its content hash, the file inside it the program
//! runs and the interpreter that runs it ([`tilo_actions::remote::launch_attestation`]). The
//! daemon makes it from what it verified itself, never from anything the program or its arguments
//! say, and every call of the program carries it.

use std::path::Path;
use std::sync::Arc;

use app_catalogue::apps::InstalledApp;
use tilo_actions::remote::launch_attestation::{
    LaunchStatement, ShippedRuntime, SignedLaunch, entry_stays_inside,
};

use super::Apps;

/// What signs, as this device, a launch it attests ([`tilo_server_protocol::launch`]).
pub(crate) type SignsLaunches =
    dyn Fn(LaunchStatement) -> Result<SignedLaunch, String> + Send + Sync;

impl Apps {
    /// Sign each connection program this daemon starts for its holder with `signs` from now on.
    pub(crate) fn sign_launches_with(&self, signs: Arc<SignsLaunches>) {
        let _ = self.signs_launches.set(signs);
    }

    /// What this device attests about the program of `app_id`'s connection it starts in
    /// `workspace` for `holder`: the installed package whose signed record it verified, the file
    /// inside it that the program runs, and the interpreter bundle a launch runs it under.
    ///
    /// # Errors
    /// The package does not verify, its entry is no file inside it, its interpreter is not
    /// installed, or this device cannot sign yet.
    pub(super) fn attest_holder_launch(
        &self,
        app: &InstalledApp,
        workspace: &str,
        holder: &str,
    ) -> Result<SignedLaunch, String> {
        let refuse = |why: String| format!("refusing to start {}'s connection: {why}", app.app_id);
        let original = self.original_launch(app)?;
        let package: [u8; 32] = hex::decode(&original.package_hash)
            .ok()
            .and_then(|bytes| bytes.try_into().ok())
            .ok_or_else(|| refuse("its package names no content hash".to_owned()))?;
        let entrypoint = app
            .manifest
            .entrypoint
            .as_ref()
            .ok_or_else(|| refuse("its package names no program".to_owned()))?;
        // A program a runtime runs is its script, or the module the runtime loads; any other is
        // the package's own binary.
        let entry = match (&entrypoint.runtime, &entrypoint.script) {
            (Some(_), Some(script)) => script,
            _ => &entrypoint.bin,
        };
        let entry = entry_inside(&app.payload_root, entry).ok_or_else(|| {
            refuse(format!(
                "its program {} is not a file inside its package",
                entry.display()
            ))
        })?;
        let runtime = match &entrypoint.runtime {
            None => None,
            Some(raw) => Some(
                launcher::run::runtime_bundle_dir(raw)
                    .as_deref()
                    .and_then(shipped_runtime)
                    .ok_or_else(|| refuse(format!("its interpreter {raw} is not installed")))?,
            ),
        };
        let signs = self
            .signs_launches
            .get()
            .ok_or_else(|| refuse("this computer cannot sign for it yet".to_owned()))?;
        signs(LaunchStatement {
            workspace: workspace.to_owned(),
            app: app.app_id.as_str().to_owned(),
            package,
            entry,
            runtime,
            holder: holder.to_owned(),
            connection: tilo_action_policy::roles::connection_id(app.app_id.as_str()),
            issued_at_ns: tilo_clock::unix_now_ns(),
            signer: [0; 32],
        })
        .map_err(refuse)
    }
}

/// `entry`, a path the package's manifest names, as a path inside the package at `payload_root`,
/// where it is a file there: `None` for a path out of the package, or one that names no file in
/// it (a link out of it included).
fn entry_inside(payload_root: &Path, entry: &Path) -> Option<String> {
    let text = entry.to_str()?;
    if !entry_stays_inside(text) {
        return None;
    }
    let root = payload_root.canonicalize().ok()?;
    let file = root.join(text).canonicalize().ok()?;
    (file.starts_with(&root) && file.is_file()).then(|| text.to_owned())
}

/// The interpreter bundle at `dir`, by its path and the SHA-256 of its signed manifest, which
/// lists the hash of every file in it: `None` where it holds no manifest.
pub(crate) fn shipped_runtime(dir: &Path) -> Option<ShippedRuntime> {
    use sha2::Digest as _;
    let manifest = std::fs::read(dir.join(runtime_bundle::BUNDLE_MANIFEST_FILENAME)).ok()?;
    Some(ShippedRuntime {
        path: dir.to_str()?.to_owned(),
        sha256: sha2::Sha256::digest(&manifest).into(),
    })
}

/// What a test's device attests for `holder`, signed by no key: what a launch record keeps, for a
/// test that never shows it to a host.
#[cfg(test)]
pub(crate) fn unsigned_for(holder: &str) -> Box<SignedLaunch> {
    Box::new(SignedLaunch::new(
        LaunchStatement {
            workspace: String::new(),
            app: String::new(),
            package: [0; 32],
            entry: "main".into(),
            runtime: None,
            holder: holder.to_owned(),
            connection: String::new(),
            issued_at_ns: 0,
            signer: [0; 32],
        },
        [0; 64],
        Vec::new(),
    ))
}

/// What signs a test's launches: nothing, so each is kept as the daemon made it
/// ([`unsigned_for`]'s kind).
#[cfg(test)]
pub(crate) fn unsigned_launches() -> Arc<SignsLaunches> {
    Arc::new(|statement| Ok(SignedLaunch::new(statement, [0; 64], Vec::new())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_program_is_a_file_inside_its_package() {
        let package = tempfile::tempdir().unwrap();
        let root = package.path();
        std::fs::create_dir(root.join("bin")).unwrap();
        std::fs::write(root.join("main.js"), "run()").unwrap();
        std::fs::write(root.join("bin/bridge"), "").unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("evil.js"), "").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(outside.path().join("evil.js"), root.join("link.js")).unwrap();
        assert_eq!(
            entry_inside(root, Path::new("main.js")).as_deref(),
            Some("main.js")
        );
        assert_eq!(
            entry_inside(root, Path::new("bin/bridge")).as_deref(),
            Some("bin/bridge")
        );
        for refused in ["../evil.js", "/etc/passwd", "bin", "missing.js", "link.js"] {
            assert_eq!(entry_inside(root, Path::new(refused)), None, "{refused}");
        }
    }

    #[test]
    fn an_interpreter_is_named_by_its_signed_manifest() {
        let bundle = tempfile::tempdir().unwrap();
        assert_eq!(
            shipped_runtime(bundle.path()),
            None,
            "no manifest, no interpreter"
        );
        std::fs::write(
            bundle.path().join(runtime_bundle::BUNDLE_MANIFEST_FILENAME),
            "a",
        )
        .unwrap();
        let first = shipped_runtime(bundle.path()).unwrap();
        std::fs::write(
            bundle.path().join(runtime_bundle::BUNDLE_MANIFEST_FILENAME),
            "b",
        )
        .unwrap();
        assert_ne!(
            shipped_runtime(bundle.path()).unwrap(),
            first,
            "another bundle, another hash"
        );
    }
}
