use super::*;

fn manifest(kind: &str, entrypoint_type: &str) -> ManifestView {
    crate::manifest::test_manifest(
        &format!("id = \"so.tilo.worker\"\nversion = \"1\"\nkind = \"{kind}\""),
        &format!("[entrypoint]\nbin = \"bin/worker\"\ntype = \"{entrypoint_type}\"\n"),
    )
}

/// A page opened for an agent reaches the app as its address and then the app's visitor switch, so the
/// window browses without the person's sign-ins; without the switch the app is handed the address
/// alone.
#[test]
fn a_visitor_launch_hands_the_app_its_visitor_switch() {
    let mut opts = LaunchOptions {
        open_uri: Some("https://example.com/".into()),
        ..LaunchOptions::default()
    };
    assert_eq!(gui_open_args(&opts), ["https://example.com/"]);
    opts.open_as_visitor = true;
    assert_eq!(
        gui_open_args(&opts),
        [
            "https://example.com/",
            runtime_portal::process_link::VISITOR_WINDOW_FLAG
        ]
    );
}

fn service_options() -> LaunchOptions {
    LaunchOptions {
        mode: LaunchMode::Service {
            passthrough_argv: vec!["--serve".into()],
        },
        ..LaunchOptions::default()
    }
}

tilo_test_env::scenario! {
    fn service_launches_are_confined_to_what_was_admitted;

    phase owned_service_refuses_policy_relaxation_before_touching_installation;
    {
        let strict = LaunchOptions {
            mode: LaunchMode::Service {
                passthrough_argv: vec![],
            },
            expected_package_hash: Some("not-an-installed-package".into()),
            ..LaunchOptions::default()
        };
        let mut variants = Vec::new();
        let mut opts = strict.clone();
        opts.mode = LaunchMode::Gui;
        variants.push(opts);
        let mut opts = strict.clone();
        opts.expected_package_hash = None;
        variants.push(opts);
        let mut opts = strict.clone();
        opts.landlock_enforce = false;
        variants.push(opts);
        let mut opts = strict.clone();
        opts.landlock_best_effort = true;
        variants.push(opts);
        let mut opts = strict.clone();
        opts.allow_missing_runtime = true;
        variants.push(opts);
        let mut opts = strict;
        opts.allow_unsigned_runtime = true;
        variants.push(opts);
        for opts in variants {
            let result = validate_owned_service_options(&opts);
            assert!(
                matches!(result, Err(LaunchError::InvalidServiceLaunch(message))
                    if message == "owned service requires signed, confined, identity-free launch")
            );
        }
    }

    phase owned_service_requires_original_installation;
    {
        let opts = LaunchOptions {
            mode: LaunchMode::Service {
                passthrough_argv: vec![],
            },
            expected_package_hash: Some("not-an-installed-package".into()),
            // Omitted app id means no installation lookup can touch user state.
            app_id: None,
            ..LaunchOptions::default()
        };
        validate_owned_service_options(&opts).unwrap();
        let result = verified_original_manifest(
            Path::new("/missing/owned-service.toml"),
            Path::new("/missing/payload"),
            &opts,
            "not-an-installed-package",
        );
        assert!(
            matches!(result, Err(LaunchError::InvalidServiceLaunch(message))
                if message == "original signed package launch changed")
        );
    }

    phase signal_source_manifest_is_admitted_as_a_headless_managed_service;
    {
        let manifest: ManifestView =
            toml::from_str(include_str!("../../signal-provider.toml")).unwrap();
        let options = LaunchOptions {
            app_id: Some("so.tilo.signal-provider".into()),
            mode: LaunchMode::Service {
                passthrough_argv: vec![],
            },
            no_services: true,
            ..LaunchOptions::default()
        };
        assert_eq!(
            manifest.entrypoint.cli_bin(),
            Some("bin/tilo-signal-provider")
        );
        validate_launch_mode(&manifest, &options).unwrap();
    }

    phase managed_service_launches_are_confined_to_headless_service_packages;
    {
        {
            let service = manifest("service", "cli");
            assert!(validate_launch_mode(&service, &service_options()).is_ok());
            assert!(matches!(
                validate_launch_mode(&manifest("app", "cli"), &service_options()),
                Err(LaunchError::InvalidServiceLaunch(_))
            ));
            assert!(matches!(
                validate_launch_mode(&manifest("service", "gui"), &service_options()),
                Err(LaunchError::InvalidServiceLaunch(_))
            ));
        }
        {
            let manifest = manifest("service", "cli");
            let display = LaunchOptions {
                wayland_socket: Some("/run/user/1000/wayland-0".into()),
                ..service_options()
            };
            assert!(validate_launch_mode(&manifest, &display).is_err());
            let document = LaunchOptions {
                open_document: Some("/tmp/document".into()),
                ..service_options()
            };
            assert!(validate_launch_mode(&manifest, &document).is_err());
        }
        {
            let service = LaunchOptions {
                app_id: Some("so.tilo.other".into()),
                ..service_options()
            };
            assert!(matches!(
                validate_launch_mode(&manifest("service", "cli"), &service),
                Err(LaunchError::AppIdMismatch { .. })
            ));
            let gui = LaunchOptions {
                app_id: Some("so.tilo.other".into()),
                ..LaunchOptions::default()
            };
            assert!(matches!(
                validate_launch_mode(&manifest("app", "gui"), &gui),
                Err(LaunchError::AppIdMismatch { .. })
            ));
            let exact = LaunchOptions {
                app_id: Some("so.tilo.worker".into()),
                ..LaunchOptions::default()
            };
            assert!(validate_launch_mode(&manifest("app", "gui"), &exact).is_ok());
        }
    }
}

/// An installed, signed package in a store of its own, as a device's store keeps it, for the
/// refusals a launch gives when what is installed is not what it names.
#[cfg(test)]
mod installed_reasons {
    use super::*;

    pub(crate) const APP: &str = "so.tilo.worker";

    pub(crate) struct Store {
        pub(crate) root: std::path::PathBuf,
    }

    impl Store {
        pub(crate) fn new(base: &std::path::Path) -> Self {
            let root = base.join("store");
            std::fs::create_dir_all(root.join("pkgs")).unwrap();
            Self { root }
        }

        /// Install `files` under `id` with the signed manifest `text`, which the signed record
        /// keeps as its bytes: answers the row the store's registry holds.
        pub(crate) fn install(
            &self,
            id: &str,
            text: &str,
            files: &[(&str, &[u8])],
        ) -> package_store::registry::InstalledPackage {
            use ed25519_dalek::{Signer as _, SigningKey};
            use tilo_app_package::{BlobHash, Collection, SignedRoot};
            let key = SigningKey::from_bytes(&[7_u8; 32]);
            let manifest_bytes = text.as_bytes().to_vec();
            let collection = Collection::from_entries(
                files
                    .iter()
                    .map(|(path, bytes)| ((*path).to_string(), BlobHash::of(bytes))),
            );
            let collection_bytes = collection.encode();
            let mut signed = SignedRoot::unsigned(
                BlobHash::of(&manifest_bytes),
                BlobHash::of(&collection_bytes),
                key.verifying_key().to_bytes(),
            );
            // The signed bytes say whether a signature is there, so it is set before signing.
            signed.signature = Some([0; 64]);
            signed.signature = Some(key.sign(&signed.signing_bytes()).to_bytes());
            let signed_bytes = signed.encode().to_vec();
            let hex = BlobHash::of(&signed_bytes).to_hex();
            let payload = self.root.join("pkgs").join(&hex);
            std::fs::create_dir_all(&payload).unwrap();
            for (path, bytes) in files {
                let file = payload.join(path);
                std::fs::create_dir_all(file.parent().unwrap()).unwrap();
                std::fs::write(&file, bytes).unwrap();
            }
            let meta = self.root.join("pkgs").join(format!("{hex}.pkg"));
            std::fs::create_dir_all(&meta).unwrap();
            std::fs::write(meta.join("signed-root"), &signed_bytes).unwrap();
            std::fs::write(meta.join("manifest.toml"), &manifest_bytes).unwrap();
            std::fs::write(meta.join("collection.qcl"), &collection_bytes).unwrap();
            let package = package_store::registry::InstalledPackage {
                id: id.to_owned(),
                version: "1".to_owned(),
                package_id_hex: hex,
                payload_root: payload,
                manifest_path: meta.join("manifest.toml"),
                publisher_key_hex: hex::encode(key.verifying_key().to_bytes()),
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
            };
            std::fs::write(
                package_store::layout::Layout::new(&self.root).registry(),
                format!(
                    "[[entry]]\nid = {:?}\nversion = {:?}\npackage_id_hex = {:?}\n\
                     payload_root = {:?}\nmanifest_path = {:?}\npublisher_key_hex = {:?}\n",
                    package.id,
                    package.version,
                    package.package_id_hex,
                    package.payload_root.display().to_string(),
                    package.manifest_path.display().to_string(),
                    package.publisher_key_hex,
                ),
            )
            .unwrap();
            package
        }

        /// The launch options an installed app's service launch is verified with.
        pub(crate) fn options(&self) -> LaunchOptions {
            LaunchOptions {
                app_id: Some(APP.to_owned()),
                mode: LaunchMode::Service {
                    passthrough_argv: vec![],
                },
                apps_store: Some(AppsStore {
                    user: self.root.clone(),
                    system: None,
                }),
                ..LaunchOptions::default()
            }
        }
    }

    /// A manifest of `id` that a service launch of [`APP`] admits.
    pub(crate) fn manifest_text(id: &str) -> String {
        format!(
            "[package]\nid = {id:?}\nversion = \"1\"\nkind = \"service\"\n\
             [publisher]\nidentity = \"ed25519:{}\"\n\
             [sandbox]\nnamespaces = []\nseccomp = \"tilo-default\"\nlandlock = \"strict\"\n\
             [sandbox.net]\nmode = \"off\"\n\
             [entrypoint]\nbin = \"bin/worker\"\ntype = \"cli\"\n",
            "00".repeat(32)
        )
    }
}

// Every way the installation a launch is verified against can differ answers its own sentence,
// naming the fact that changed; none of the checks is relaxed.
#[cfg(test)]
tilo_test_env::scenario! {
    fn a_refused_launch_names_the_fact_that_changed;

    phase each_fact_answers_its_own_sentence;
    {
        use installed_reasons::{APP, Store, manifest_text};
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path());
        let installed = store.install(APP, &manifest_text(APP), &[("bin/worker", b"program")]);
        let opts = store.options();
        let refused = |result: Result<ManifestView, LaunchError>| match result {
            Err(LaunchError::InvalidServiceLaunch(why)) => why,
            other => panic!("expected a refusal, got {other:?}"),
        };

        // Another build than the one the launch was decided for.
        let why = refused(verified_original_manifest(
            &installed.manifest_path,
            &installed.payload_root,
            &opts,
            &"ff".repeat(32),
        ));
        assert!(why.contains("the signed package root changed"), "{why}");
        assert!(why.contains(&installed.package_id_hex), "{why}");

        // Another manifest path, and another payload tree.
        let why = refused(verified_original_manifest(
            &dir.path().join("elsewhere/manifest.toml"),
            &installed.payload_root,
            &opts,
            &installed.package_id_hex,
        ));
        assert!(why.contains("the manifest changed"), "{why}");
        assert!(why.contains("elsewhere/manifest.toml"), "{why}");
        let why = refused(verified_original_manifest(
            &installed.manifest_path,
            &dir.path().join("elsewhere/payload"),
            &opts,
            &installed.package_id_hex,
        ));
        assert!(why.contains("the payload changed"), "{why}");
        assert!(why.contains("elsewhere/payload"), "{why}");

        // Its files rewritten under it.
        std::fs::write(installed.payload_root.join("bin/worker"), b"tampered").unwrap();
        let why = refused(verified_original_manifest(
            &installed.manifest_path,
            &installed.payload_root,
            &opts,
            &installed.package_id_hex,
        ));
        assert!(
            why.contains("the payload is not the one the package was signed with"),
            "{why}"
        );
        std::fs::write(installed.payload_root.join("bin/worker"), b"program").unwrap();

        // Its signed record gone.
        std::fs::remove_file(
            package_store::integrity::record_dir(&installed).join("signed-root"),
        )
        .unwrap();
        let why = refused(verified_original_manifest(
            &installed.manifest_path,
            &installed.payload_root,
            &opts,
            &installed.package_id_hex,
        ));
        assert!(
            why.contains("the payload cannot be read to verify it"),
            "{why}"
        );
        assert!(why.contains("no integrity record"), "{why}");

        // Its signed manifest unreadable, and one naming another app.
        let broken = store.install(APP, "not a manifest at all", &[("bin/worker", b"program")]);
        let why = refused(verified_original_manifest(
            &broken.manifest_path,
            &broken.payload_root,
            &opts,
            &broken.package_id_hex,
        ));
        assert!(why.contains("its signed manifest cannot be read"), "{why}");
        let named = store.install(
            APP,
            &manifest_text("so.tilo.other"),
            &[("bin/worker", b"program")],
        );
        let why = refused(verified_original_manifest(
            &named.manifest_path,
            &named.payload_root,
            &opts,
            &named.package_id_hex,
        ));
        assert!(
            why.contains("its signed manifest names `so.tilo.other`"),
            "{why}"
        );

        // An app the store the launch names does not hold.
        let elsewhere = Store::new(&dir.path().join("other"));
        let why = refused(verified_original_manifest(
            &installed.manifest_path,
            &installed.payload_root,
            &elsewhere.options(),
            &installed.package_id_hex,
        ));
        assert!(why.contains("is not installed in this device's store"), "{why}");
    }
}
