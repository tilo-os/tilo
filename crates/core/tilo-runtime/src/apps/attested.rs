//! What this device attests about a connection program it starts for the person who holds the
//! app's connection: the package it runs from by its content hash, the file inside it the program
//! runs and the interpreter that runs it ([`tilo_actions::remote::launch_attestation`]). The
//! daemon makes it from what it verified itself, never from anything the program or its arguments
//! say, and every call of the program carries it.

use std::path::Path;
use std::sync::Arc;

use app_catalogue::apps::InstalledApp;
use tilo_actions::remote::launch_attestation::{
    LaunchStatement, Lines, ShippedRuntime, SignedLaunch, entry_stays_inside,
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

    /// The lines this device hands the connection programs it starts ([`Lines`]).
    pub(crate) fn lines(&self) -> &Lines {
        &self.launched.3
    }

    /// What this device attests about the program of `app_id`'s connection it starts in
    /// `workspace` for `holder`: the installed package whose signed record it verified, the file
    /// the program runs, the interpreter bundle a launch runs it under, and a line opened for this
    /// launch alone, which closes when the launch ends ([`super::Launched::forget`]).
    ///
    /// # Errors
    /// The package does not verify, its entry is no file inside the package or the runtime bundle
    /// the entrypoint's binary lives in, its interpreter is not one a runtime publisher the system
    /// lists signed, or this device cannot sign yet.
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
        // The runtime bundle its entrypoint names, found and verified as a launch finds it: a
        // tilolang app's own process runs this bundle's binary, not a file of the package.
        let runtime = match &entrypoint.runtime {
            None => None,
            Some(raw) => {
                let dir = launcher::run::runtime_bundle_dir(raw)
                    .ok_or_else(|| refuse(format!("its interpreter {raw} is not installed")))?;
                let accepted = accepted_runtime(&dir).ok_or_else(|| {
                    refuse(format!(
                        "its interpreter {raw} is not installed, or no runtime publisher this \
                         system lists signed it"
                    ))
                })?;
                Some((dir, accepted))
            }
        };
        // The file the program runs, and the root it must be a file inside: a runtime runs the
        // script its entrypoint names, the package's file; an entrypoint that names a runtime and
        // no script runs that runtime's own binary, which a launch takes from the runtime bundle
        // ([`launcher::sandbox::entry_root_for`]), never from the package; any other runs the
        // package's own binary.
        let (entry, root, place) = match (&runtime, &entrypoint.script) {
            (Some(_), Some(script)) => (script.as_path(), app.payload_root.as_path(), "package"),
            (Some((dir, _)), None) => (entrypoint.bin.as_path(), dir.as_path(), "runtime bundle"),
            (None, _) => (
                entrypoint.bin.as_path(),
                app.payload_root.as_path(),
                "package",
            ),
        };
        let entry = entry_inside(root, entry).ok_or_else(|| {
            refuse(format!(
                "its program {} is not a file inside its {place}",
                entry.display()
            ))
        })?;
        let runtime = runtime.map(|(_, accepted)| accepted);
        let signs = self
            .signs_launches
            .get()
            .ok_or_else(|| refuse("this computer cannot sign for it yet".to_owned()))?;
        let line = self.lines().open();
        signs(LaunchStatement {
            workspace: workspace.to_owned(),
            app: app.app_id.as_str().to_owned(),
            package,
            entry,
            runtime,
            holder: holder.to_owned(),
            connection: tilo_action_policy::roles::connection_id(app.app_id.as_str()),
            line: line.nonce(),
            issued_at_ns: tilo_clock::unix_now_ns(),
            signer: [0; 32],
        })
        .map_err(|why| {
            self.lines().close(line.nonce());
            refuse(why)
        })
    }

    /// The open line `launch` names, as the caller of the program it attests carries it.
    ///
    /// # Errors
    /// The line closed.
    pub(super) fn open_line(
        &self,
        launch: &SignedLaunch,
    ) -> Result<tilo_actions::remote::launch_attestation::OpenLine, String> {
        self.lines()
            .line(launch.statement().line)
            .ok_or_else(|| tilo_server_protocol::launch::LaunchError::LineClosed.to_string())
    }

    /// Close the line `acts_for` names, where it is a held connection's: what a launch that never
    /// started its program, or that ended, leaves.
    pub(super) fn close_line(&self, acts_for: &crate::seats::ActsFor) {
        close_line_of(self.lines(), acts_for);
    }
}

/// The line of a held connection's launch whose program has not started yet: closed again when
/// the launch is given up before it starts ([`Self::started`]).
pub(super) struct Unstarted<'a> {
    lines: &'a Lines,
    line: Option<[u8; 32]>,
}

impl<'a> Unstarted<'a> {
    /// The line `acts_for` names, on `lines`.
    pub(super) fn of(lines: &'a Lines, acts_for: &crate::seats::ActsFor) -> Self {
        let line = match acts_for {
            crate::seats::ActsFor::Holder(_, launch) => Some(launch.statement().line),
            _ => None,
        };
        Self { lines, line }
    }

    /// The program started: its launch's record keeps the line from now on.
    pub(super) fn started(mut self) {
        self.line = None;
    }
}

impl Drop for Unstarted<'_> {
    fn drop(&mut self) {
        if let Some(line) = self.line {
            self.lines.close(line);
        }
    }
}

/// [`Apps::close_line`], on `lines`.
pub(super) fn close_line_of(lines: &Lines, acts_for: &crate::seats::ActsFor) {
    if let crate::seats::ActsFor::Holder(_, launch) = acts_for {
        lines.close(launch.statement().line);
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

/// Where this device looks for the interpreters a connection program may run under: the ones the
/// system image ships, and the device's own runtime store. The one place that says which sources
/// count; each bundle found in them is still checked ([`accepted_runtime`]).
fn runtime_roots() -> Vec<std::path::PathBuf> {
    [
        Some(runtime_bundle::system_bundle_path("")),
        launcher::runtime_resident::user_runtime_root(),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// The interpreter bundle at `dir`, where a runtime publisher the system lists signed it and every
/// byte of it is the one signed ([`launcher::run::listed_runtime_bundle`]): never one any key
/// signed, an app's own publisher's, or one found on a search path.
pub(crate) fn accepted_runtime(dir: &Path) -> Option<ShippedRuntime> {
    match launcher::run::listed_runtime_bundle(dir) {
        Ok(_) => shipped_runtime(dir),
        Err(why) => {
            tracing::warn!(bundle = %dir.display(), %why, "an interpreter is not one a connection program may run under");
            None
        }
    }
}

/// The interpreters a connection program may run under here: each bundle of [`runtime_roots`]
/// that [`accepted_runtime`] accepts.
pub(crate) fn accepted_runtimes() -> Vec<ShippedRuntime> {
    let mut runtimes: Vec<ShippedRuntime> = runtime_roots()
        .iter()
        .filter_map(|root| std::fs::read_dir(root).ok())
        .flatten()
        .flatten()
        .filter_map(|bundle| accepted_runtime(&bundle.path()))
        .collect();
    runtimes.sort();
    runtimes.dedup();
    runtimes
}

/// What the broker checks each call of a connection program this device started against
/// ([`tilo_app_host::LaunchSources`]): the workspaces' installed releases as this device holds
/// them, its installed packages' files, the interpreters it accepts and the lines it handed.
pub(crate) struct DeviceSources {
    pub(crate) apps: Arc<Apps>,
    pub(crate) copies: tilo_workspace_service::workspaces::Workspaces,
}

impl tilo_app_host::LaunchSources for DeviceSources {
    fn installed_package(&self, workspace: &str, app: &str) -> Option<[u8; 32]> {
        let copy = self
            .copies
            .copy_now(tilo_desktop_model::WorkspaceId::parse(workspace)?)?;
        let running = copy.peer.governance().app_version(app)?;
        hex::decode(&running.release.package).ok()?.try_into().ok()
    }

    fn holds(
        &self,
        app: &str,
        package: &[u8; 32],
        entry: &str,
        runtime: Option<&ShippedRuntime>,
    ) -> bool {
        let package = hex::encode(package);
        self.apps
            .catalog
            .as_ref()
            .and_then(|catalog| catalog.list().ok())
            .into_iter()
            .flatten()
            .find(|installed| installed.id == app && installed.package_id_hex == package)
            .is_some_and(|installed| {
                // A program the package carries is a file inside its payload; a runtime's own
                // program is a file inside the bundle the entrypoint names.
                entry_inside(&installed.payload_root, Path::new(entry)).is_some()
                    || runtime.is_some_and(|runtime| {
                        entry_inside(Path::new(&runtime.path), Path::new(entry)).is_some()
                    })
            })
    }

    fn runtimes(&self) -> Vec<ShippedRuntime> {
        accepted_runtimes()
    }

    fn lines(&self) -> &Lines {
        self.apps.lines()
    }
}

/// The interpreter bundle at `dir`, by its path and the SHA-256 of its signed manifest, which
/// lists the hash of every file in it: `None` where it holds no manifest.
fn shipped_runtime(dir: &Path) -> Option<ShippedRuntime> {
    use sha2::Digest as _;
    let manifest = std::fs::read(dir.join(runtime_bundle::BUNDLE_MANIFEST_FILENAME)).ok()?;
    Some(ShippedRuntime {
        path: dir.to_str()?.to_owned(),
        sha256: sha2::Sha256::digest(&manifest).into(),
    })
}

/// What a test's device signs its launches with: a key of its own, certified by a root of its own.
#[cfg(test)]
pub(crate) fn test_signer() -> Arc<SignsLaunches> {
    let root = ed25519_dalek::SigningKey::from_bytes(&[11; 32]);
    let key = ed25519_dalek::SigningKey::from_bytes(&[12; 32]);
    let mut cert = tilo_user_identity::DeviceCert {
        user_public_key: root.verifying_key().to_bytes(),
        device_public_key: key.verifying_key().to_bytes(),
        device_label: "test".into(),
        capabilities: tilo_user_identity::DeviceCapabilities::primary(),
        issued_at_ns: 1,
        expires_at_ns: None,
        signature: [0; 64],
        issuer: None,
    };
    tilo_user_identity::sign_device_cert(&mut cert, &root).unwrap();
    Arc::new(move |statement| {
        tilo_server_protocol::launch::sign_launch_now(statement, &cert, &key)
            .map_err(|error| error.to_string())
    })
}

#[cfg(test)]
impl Apps {
    /// What this device attests for `holder`'s connection program of `app` in `workspace`, signed
    /// as the device signs its launches, on a line opened for it: a test's launch of a program
    /// it never starts.
    pub(crate) fn signed_for_test(
        &self,
        (workspace, app): (&str, &str),
        holder: &str,
    ) -> Box<SignedLaunch> {
        let line = self.lines().open();
        let signs = self
            .signs_launches
            .get()
            .expect("the device signs its launches");
        Box::new(
            signs(LaunchStatement {
                workspace: workspace.to_owned(),
                app: app.to_owned(),
                package: [0; 32],
                entry: "main".into(),
                runtime: None,
                holder: holder.to_owned(),
                connection: tilo_action_policy::roles::connection_id(app),
                line: line.nonce(),
                issued_at_ns: tilo_clock::unix_now_ns(),
                signer: [0; 32],
            })
            .expect("the device signs it"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bundle of `version` under `root`, signed by `identity` where one is given, built as a
    /// development session bakes its interpreters (`tilo-runtime-bundle build --identity`).
    fn bundle(
        root: &Path,
        version: &str,
        identity: Option<&runtime_bundle::Identity>,
    ) -> std::path::PathBuf {
        let work = root.join(format!("work-{version}"));
        let host = work.join("host");
        let loader = runtime_bundle::host_minimal_paths_for(std::env::consts::ARCH).unwrap()[0]
            .trim_start_matches('/');
        std::fs::create_dir_all(host.join(loader).parent().unwrap()).unwrap();
        std::fs::write(host.join(loader), [1; 64]).unwrap();
        let key = identity.map(|identity| {
            let path = work.join("identity.json");
            std::fs::write(&path, identity.to_json_bytes()).unwrap();
            path
        });
        let out = root.join("runtimes").join(version);
        runtime_bundle::build_bundle_with(
            &out,
            version,
            &runtime_bundle::BuildOptions {
                from: Some(&host),
                arch: Some(std::env::consts::ARCH),
                identity: key.as_deref(),
                extra_libs: &[],
                extra_bins: &[],
            },
        )
        .unwrap();
        out
    }

    /// A development session's interpreters are the ones it baked into its own store
    /// (`TILO_RUNTIME_BUNDLE_DIR`) and signed with its own publisher key, which it lists in the
    /// publisher file it names (`TILO_LAUNCHER_TRUSTED_PUBLISHERS_FILE`; `nested-session.sh`,
    /// `shell-run.sh`, the walks). A connection program may run under exactly those: found
    /// through the same roots a device reads, and checked as a device checks them. One no key
    /// signed, or another key than the listed one, is refused.
    #[cfg(unix)]
    #[test]
    fn a_development_sessions_signed_interpreter_is_accepted_and_an_unsigned_one_refused() {
        let dir = tempfile::tempdir().unwrap();
        let session = runtime_bundle::Identity::generate();
        let stranger = runtime_bundle::Identity::generate();
        let signed = bundle(dir.path(), "1.4.5+bun", Some(&session));
        let unsigned = bundle(dir.path(), "1.4.6+bun", None);
        let other = bundle(dir.path(), "1.4.7+bun", Some(&stranger));
        let listed = dir.path().join("runtime-publishers.txt");
        std::fs::write(&listed, format!("{}\n", session.public_key_hex())).unwrap();
        let mut env = tilo_test_env::ScopedEnv::new();
        env.set(runtime_bundle::RUNTIME_DIR_ENV, dir.path().join("runtimes"))
            .set(launcher::dev_env::TRUSTED_PUBLISHERS_FILE_ENV, &listed);

        let accepted = accepted_runtimes();
        assert_eq!(
            accepted,
            [shipped_runtime(&signed).unwrap()],
            "the session's own signed interpreter is accepted, and nothing else"
        );
        assert!(
            accepted_runtime(&unsigned).is_none(),
            "an interpreter no key signed is refused"
        );
        assert!(
            accepted_runtime(&other).is_none(),
            "an interpreter another key signed is refused"
        );
    }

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
