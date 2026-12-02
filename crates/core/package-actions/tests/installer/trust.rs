//! The `app` trust flags end to end, on `.tapp` files built in-process (the package CLI
//! would be a circular workspace dependency) and driven through the built binary with
//! `XDG_CONFIG_HOME` and `XDG_DATA_HOME` in a tempdir.

use std::path::Path;

use ed25519_dalek::{Signer, SigningKey};
use tilo_app_package::manifest::TrustAttestation;
use tilo_app_package::trust::{
    AttestorScope, RevocationList, RevokedKey, TrustedAttestor, TrustedAttestors,
    attestation_preimage,
};
use tilo_app_package::{Manifest, SigningIdentity, pack};

use crate::installer::support::{build_tapp, fresh_key};

const SAMPLE_APP_MANIFEST_TEMPLATE: &str = r#"
[package]
id          = "so.tilo.editor"
version     = "1.4.2"
kind        = "app"
runtime     = "tilo-runtime/2025.06"

[publisher]
identity    = "ed25519:<HEX>"
signature   = ""

[sandbox]
namespaces  = ["user", "pid", "uts", "ipc", "mount", "net"]
seccomp     = "tilo-default"
landlock    = "strict"

[sandbox.net]
mode = "off"

[sandbox.services]
collab      = "required@<COLLAB>"
tilo-fs      = "required@<FS>"

[entrypoint]
bin             = "bin/editor"
splash-segments = ["bin/editor[0x0:0x300000]", "share/splash.png"]
splash-budget   = 100

[providers]
mime = ["application/vnd.oasis.opendocument.text"]
ext  = ["odt"]
"#;

fn write_payload(dir: &Path) {
    std::fs::create_dir_all(dir.join("bin")).unwrap();
    std::fs::create_dir_all(dir.join("share")).unwrap();
    std::fs::write(dir.join("bin/editor"), b"#!/notreal").unwrap();
    std::fs::write(dir.join("share/splash.png"), b"PNG\x00\x00\x00").unwrap();
}

/// The version this build serves of `service`, so the fixture is refused for trust, never first
/// for being built for another version of Tilo.
fn served(service: &str) -> u32 {
    package_store::interfaces::system_interfaces()
        .expect("the build carries its interfaces")
        .version(service)
        .unwrap_or_else(|| panic!("the image serves no {service}"))
}

fn manifest(pub_hex: &str) -> Manifest {
    let src = SAMPLE_APP_MANIFEST_TEMPLATE
        .replace("<HEX>", pub_hex)
        .replace("<COLLAB>", &served("collab").to_string())
        .replace("<FS>", &served("tilo-fs").to_string());
    Manifest::from_toml_str(&src).expect("decode")
}

/// [`manifest`] bringing no runtime: what a live install can make here, so the settings check
/// is what decides rather than a runtime this test computer does not carry.
fn manifest_bringing_no_runtime(pub_hex: &str) -> Manifest {
    let src = SAMPLE_APP_MANIFEST_TEMPLATE
        .replace("runtime     = \"tilo-runtime/2025.06\"\n", "")
        .replace("<HEX>", pub_hex)
        .replace("<COLLAB>", &served("collab").to_string())
        .replace("<FS>", &served("tilo-fs").to_string());
    Manifest::from_toml_str(&src).expect("decode")
}

fn attest_and_inject(
    manifest: &mut Manifest,
    payload_dir: &Path,
    publisher_sk: &SigningKey,
    attestor_id: &str,
    attestor_sk: &SigningKey,
) {
    // The payload root hash does not depend on attestation contents, so one throwaway pack gives the
    // value to sign over.
    let identity = SigningIdentity::from_signing_key(publisher_sk.clone());
    let signed = pack(payload_dir, manifest, &identity)
        .expect("throwaway pack")
        .meta
        .root;
    let preimage = attestation_preimage(
        &signed.payload_root_hash,
        &publisher_sk.verifying_key().to_bytes(),
    );
    let sig = attestor_sk.sign(&preimage).to_bytes();
    manifest
        .trust
        .attested_by
        .retain(|a| a.attestor != attestor_id);
    manifest.trust.attested_by.push(TrustAttestation {
        attestor: attestor_id.into(),
        claim_hex: String::new(),
        signature_hex: hex::encode(sig),
    });
}

/// One test's isolated data dirs and the workspace trust list its commands read.
struct TestEnv {
    home: tempfile::TempDir,
    trust: std::cell::RefCell<(Vec<TrustedAttestor>, Vec<RevokedKey>)>,
}

impl TestEnv {
    fn new() -> Self {
        Self {
            home: tempfile::tempdir().unwrap(),
            trust: std::cell::RefCell::new((Vec::new(), Vec::new())),
        }
    }

    /// The workspace's trust list, as its reading answers it.
    fn write_trusted_attestors(&self, attestors: &TrustedAttestors) {
        self.trust.borrow_mut().0.clone_from(&attestors.attestor);
    }

    fn write_revocation(&self, list: &RevocationList) {
        self.trust.borrow_mut().1.clone_from(&list.revoked);
    }

    fn cli(&self, arguments: &[&str]) -> (bool, String, String) {
        let mut cmd = crate::installer::support::cmd(self.home.path());
        let (attestors, revoked) = &*self.trust.borrow();
        let trust = serde_json::json!({
            "attestors": attestors
                .iter()
                .map(|attestor| serde_json::json!({
                    "id": attestor.id,
                    "pubkey_hex": attestor.pubkey_hex,
                    "scope": attestor.scope.render(),
                }))
                .collect::<Vec<_>>(),
            "revoked": revoked,
        });
        cmd.env("TILO_WORKSPACE_TRUST", trust.to_string());
        cmd.args(arguments);
        crate::installer::support::run(cmd)
    }

    /// The output of installing `tapp` with `extra`. Every install here is about signature policy, so
    /// the runtime bundle the fixture declares but does not ship is let through.
    fn install(&self, tapp: &Path, extra: &[&str]) -> (bool, String, String) {
        let tapp = tapp.to_str().unwrap();
        let arguments = [&["install", tapp, "--ignore-missing-runtime"][..], extra].concat();
        self.cli(&arguments)
    }
}

tilo_test_env::scenario! {
    fn publisher_trust_checks_installs;

    phase required_attestors_check_installs_with_optional_self_signed_fallback;
    {
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let manifest = manifest(&publisher_pub_hex);

            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors::default());
            env.write_revocation(&RevocationList::default());

            let (ok, _stdout, stderr) =
                env.install(&tapp_path, &["--require-attestor", "tilo-curated/2026.07"]);
            assert!(!ok, "expected refusal, stderr: {stderr}");
            assert!(
                stderr.contains("--require-attestor")
                    && (stderr.contains("self-signed")
                        || stderr.contains("verified as")
                        || stderr.contains("policy refused")),
                "unexpected stderr: {stderr}"
            );
        }
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let (attestor_sk, attestor_pub_hex) = fresh_key();

            let mut manifest = manifest(&publisher_pub_hex);
            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());
            attest_and_inject(
                &mut manifest,
                payload_dir.path(),
                &publisher_sk,
                "tilo-curated/2026.07",
                &attestor_sk,
            );

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors {
                attestor: vec![TrustedAttestor {
                    id: "tilo-curated/2026.07".into(),
                    pubkey_hex: attestor_pub_hex,
                    scope: AttestorScope::All,
                }],
            });
            env.write_revocation(&RevocationList::default());

            let (ok, stdout, stderr) =
                env.install(&tapp_path, &["--require-attestor", "tilo-curated/2026.07"]);
            assert!(ok, "expected success, stdout={stdout} stderr={stderr}");
            assert!(stdout.contains("installed:"), "stdout: {stdout}");
            assert!(stdout.contains("attested"), "stdout: {stdout}");
        }
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let (attestor_sk, attestor_pub_hex) = fresh_key();

            let mut manifest = manifest(&publisher_pub_hex);
            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());
            attest_and_inject(
                &mut manifest,
                payload_dir.path(),
                &publisher_sk,
                "tilo-curated/2026.07",
                &attestor_sk,
            );

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors {
                attestor: vec![TrustedAttestor {
                    id: "tilo-curated/2026.07".into(),
                    pubkey_hex: attestor_pub_hex,
                    scope: AttestorScope::All,
                }],
            });
            env.write_revocation(&RevocationList::default());

            let (ok, stdout, stderr) = env.install(
                &tapp_path,
                &[
                    "--require-attestor",
                    "tilo-curated/2026.07",
                    "--allow-self-signed",
                ],
            );
            assert!(ok, "expected success, stdout={stdout} stderr={stderr}");
            // The printed "attested" line proves the attestor path took priority.
            assert!(stdout.contains("attested"), "stdout: {stdout}");
        }
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let manifest = manifest(&publisher_pub_hex);

            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors::default());
            env.write_revocation(&RevocationList::default());

            let (ok, stdout, stderr) = env.install(
                &tapp_path,
                &[
                    "--require-attestor",
                    "tilo-curated/2026.07",
                    "--allow-self-signed",
                ],
            );
            assert!(
                ok,
                "expected success (allow-self-signed fallback), stderr: {stderr}"
            );
            assert!(stdout.contains("installed:"), "stdout: {stdout}");
            assert!(
                stderr.contains("--allow-self-signed permits") || stderr.contains("unmatched"),
                "stderr: {stderr}"
            );
        }
    }

    phase publisher_trust_refuses_revoked_warns_on_self_signed_and_binds_registry_keys;
    {
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let manifest = manifest(&publisher_pub_hex);

            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors::default());
            env.write_revocation(&RevocationList {
                revoked: vec![RevokedKey {
                    pubkey_hex: publisher_pub_hex,
                    reason: "compromised 2026-07-05".into(),
                }],
            });

            let (ok, _stdout, stderr) = env.install(&tapp_path, &[]);
            assert!(!ok, "expected refusal, stderr: {stderr}");
            assert!(
                stderr.contains("revoked") || stderr.contains("REFUSED"),
                "stderr: {stderr}"
            );
        }
        {
            // No flags: warn on a self-signed package and proceed.
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let manifest = manifest(&publisher_pub_hex);

            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());

            let tapp_path = env.home.path().join("app.tapp");
            build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());

            env.write_trusted_attestors(&TrustedAttestors::default());
            env.write_revocation(&RevocationList::default());

            let (ok, stdout, stderr) = env.install(&tapp_path, &[]);
            assert!(ok, "expected success, stderr: {stderr}");
            assert!(stdout.contains("installed:"), "stdout: {stdout}");
            assert!(
                stderr.contains("self-signed") || stderr.contains("WARN"),
                "stderr: {stderr}"
            );
        }
        {
            let env = TestEnv::new();
            let (publisher_sk, publisher_pub_hex) = fresh_key();
            let manifest = manifest(&publisher_pub_hex);
            let payload_dir = tempfile::tempdir().unwrap();
            write_payload(payload_dir.path());
            let tapp_path = env.home.path().join("app.tapp");
            let package_root = build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());
            env.write_trusted_attestors(&TrustedAttestors::default());
            env.write_revocation(&RevocationList::default());

            let (ok, _stdout, stderr) =
                env.install(&tapp_path, &["--require-publisher", &"11".repeat(32)]);
            assert!(!ok, "a different publisher key must be refused");
            assert!(
                stderr.contains("does not match --require-publisher"),
                "{stderr}"
            );

            let (ok, _stdout, stderr) = env.install(
                &tapp_path,
                &[
                    "--require-publisher",
                    &publisher_pub_hex,
                    "--require-package-root",
                    &"22".repeat(32),
                ],
            );
            assert!(!ok, "a different signed root must be refused");
            assert!(
                stderr.contains("does not match --require-package-root"),
                "{stderr}"
            );

            let (ok, stdout, stderr) = env.install(
                &tapp_path,
                &[
                    "--require-publisher",
                    &publisher_pub_hex,
                    "--require-package-root",
                    &package_root.to_hex(),
                ],
            );
            assert!(ok, "matching publisher should install: {stderr}");
            assert!(stdout.contains("installed:"));
        }
    }

    phase trust_reads_the_workspace_list;
    {
        {
            let env = TestEnv::new();
            let pubkey = "aa".repeat(32);
            env.write_trusted_attestors(&TrustedAttestors {
                attestor: vec![TrustedAttestor {
                    id: "acme/1".into(),
                    pubkey_hex: pubkey.clone(),
                    scope: AttestorScope::Prefix(vec!["so.tilo.".into()]),
                }],
            });

            let (ok, stdout, stderr) = env.cli(&["trust", "list"]);
            assert!(ok, "trust list failed: {stderr}");
            assert!(stdout.contains("acme/1"), "list stdout: {stdout}");
            assert!(stdout.contains(&pubkey), "list stdout: {stdout}");
            assert!(stdout.contains("prefix:so.tilo."), "list stdout: {stdout}");
        }
        {
            let env = TestEnv::new();
            let pubkey = "bb".repeat(32);

            let (ok, stdout, _stderr) = env.cli(&["trust", "list"]);
            assert!(ok);
            assert!(
                stdout.contains("(no trusted attestors)"),
                "stdout: {stdout}"
            );

            env.write_revocation(&RevocationList {
                revoked: vec![RevokedKey {
                    pubkey_hex: pubkey.clone(),
                    reason: "compromised".into(),
                }],
            });
            let (ok, stdout, _stderr) = env.cli(&["revoked", "list"]);
            assert!(ok);
            assert!(stdout.contains(&pubkey), "list stdout: {stdout}");
            assert!(stdout.contains("compromised"), "list stdout: {stdout}");
        }
    }
}

tilo_test_env::scenario! {
    /// Changing every setting (`settings.system`) is the Settings the system ships': a package
    /// asking for it installs only when the system store lists its publisher as its own. A
    /// self-signed build asking for it is refused, `--allow-self-signed` or not, and the refusal
    /// says why.
    fn changing_every_setting_needs_the_systems_publisher;

    phase an_offline_store_is_judged_by_its_own_list_then_the_systems;
    {
        let env = TestEnv::new();
        let (publisher_sk, publisher_pub_hex) = fresh_key();
        let mut manifest = manifest_bringing_no_runtime(&publisher_pub_hex);
        // Settings asks for it optionally: it counts all the same.
        manifest
            .capabilities
            .optional
            .push(package_store::system_settings::SETTINGS_SYSTEM.to_owned());
        let payload_dir = tempfile::tempdir().unwrap();
        write_payload(payload_dir.path());
        let tapp_path = env.home.path().join("settings.tapp");
        build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());
        let own = env.home.path().join("data").join("tilo-apps");
        std::fs::create_dir_all(&own).unwrap();
        let (other, _) = fresh_key();
        let machine = env.home.path().join("session-system");
        std::fs::create_dir_all(&machine).unwrap();
        let machine_list =
            machine.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE);
        let install = |cmd: &mut std::process::Command| {
            cmd.env("TILO_APPS_SYSTEM_DIR", &machine).args([
                "install",
                tapp_path.to_str().unwrap(),
                "--ignore-missing-runtime",
                "--allow-self-signed",
                "--force",
            ]);
        };

        // The store being built carries its own list: it decides, though the named system store
        // lists another key.
        std::fs::write(
            own.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
            format!("{publisher_pub_hex}\n"),
        )
        .unwrap();
        std::fs::write(
            &machine_list,
            format!("{}\n", hex::encode(other.verifying_key().to_bytes())),
        )
        .unwrap();
        let mut cmd = crate::installer::support::cmd(env.home.path());
        install(&mut cmd);
        let (ok, _stdout, stderr) = crate::installer::support::run(cmd);
        assert!(
            ok,
            "an offline store's own publisher list decides: {stderr}"
        );

        // Its own list gone, the named system store decides: a session's app store beside the
        // session's own system store.
        std::fs::remove_file(own.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE))
            .unwrap();
        std::fs::write(&machine_list, format!("{publisher_pub_hex}\n")).unwrap();
        let mut cmd = crate::installer::support::cmd(env.home.path());
        install(&mut cmd);
        let (ok, _stdout, stderr) = crate::installer::support::run(cmd);
        assert!(
            ok,
            "an offline store beside a named system store installs its Settings: {stderr}"
        );

        // Neither names it: refused, naming the package and its publisher.
        std::fs::write(
            &machine_list,
            format!("{}\n", hex::encode(other.verifying_key().to_bytes())),
        )
        .unwrap();
        let mut cmd = crate::installer::support::cmd(env.home.path());
        install(&mut cmd);
        let (ok, _stdout, stderr) = crate::installer::support::run(cmd);
        assert!(
            !ok,
            "an offline install the lists do not name is refused: {stderr}"
        );
        assert!(
            stderr.contains("asks to change every setting")
                && stderr.contains(&publisher_pub_hex),
            "the refusal names what it asked for and who signed it: {stderr}"
        );
    }

    phase a_list_in_the_device_store_is_not_the_systems;
    {
        let env = TestEnv::new();
        let (publisher_sk, publisher_pub_hex) = fresh_key();
        let mut manifest = manifest_bringing_no_runtime(&publisher_pub_hex);
        manifest
            .capabilities
            .required
            .push(package_store::system_settings::SETTINGS_SYSTEM.to_owned());
        let payload_dir = tempfile::tempdir().unwrap();
        write_payload(payload_dir.path());
        let tapp_path = env.home.path().join("settings.tapp");
        build_tapp(&tapp_path, &manifest, &publisher_sk, payload_dir.path());
        let device = env.home.path().join("data").join("tilo-apps");
        std::fs::create_dir_all(&device).unwrap();
        // Planted in the store the daemon keeps: a live install reads the image's list only.
        std::fs::write(
            device.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
            format!("{publisher_pub_hex}\n"),
        )
        .unwrap();
        // The daemon names no image system store, as the hosted stack's and the Lounge's do not:
        // there is no list to judge the package by, and the device store's planted one is never
        // read.
        let _daemon = crate::daemon_fixture::Daemon::start_with(
            &device,
            &[("TILO_APPS_DATA_DIR", device.to_str().unwrap())],
        );
        let mut cmd = crate::installer::support::live_cmd(env.home.path());
        cmd.args(["install", tapp_path.to_str().unwrap(), "--yes"]);
        let (ok, _stdout, stderr) = crate::installer::support::run(cmd);
        assert!(
            !ok,
            "a live device with no system store judges no package: {stderr}"
        );
        assert!(
            stderr.contains("names no system store to judge its publisher"),
            "the refusal says there is no list to read: {stderr}"
        );
    }

    phase a_development_build_is_refused_where_no_daemon_lists_its_device;
    {
        // A development build of Settings, its device's own key signing it: only a development
        // state's daemon lists that key, so any other install, an image's or a setup's, refuses
        // it, as a release build's daemon does.
        let env = TestEnv::new();
        let (device_sk, device_pub_hex) = fresh_key();
        let mut manifest = manifest(&device_pub_hex);
        manifest
            .capabilities
            .optional
            .push(package_store::system_settings::SETTINGS_SYSTEM.to_owned());
        let payload_dir = tempfile::tempdir().unwrap();
        write_payload(payload_dir.path());
        let tapp_path = env.home.path().join("settings-dev.tapp");
        let identity = tilo_app_package::SigningIdentity::from_signing_key(device_sk);
        let packed = tilo_app_package::pack_dev(
            payload_dir.path(),
            &manifest,
            &manifest.package.id,
            &identity,
        )
        .unwrap();
        tilo_app_package::tapp::write(
            std::fs::File::create(&tapp_path).unwrap(),
            &packed.meta,
            Some(&packed),
        )
        .unwrap();
        let system = env.home.path().join("system");
        std::fs::create_dir_all(&system).unwrap();
        let (image, _) = fresh_key();
        std::fs::write(
            system.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
            format!("{}\n", hex::encode(image.verifying_key().to_bytes())),
        )
        .unwrap();
        let mut cmd = crate::installer::support::cmd(env.home.path());
        cmd.env("TILO_APPS_SYSTEM_DIR", &system).args([
            "install",
            tapp_path.to_str().unwrap(),
            "--ignore-missing-runtime",
            "--allow-self-signed",
        ]);
        let (ok, _stdout, stderr) = crate::installer::support::run(cmd);
        assert!(!ok, "a development build no daemon lists the device of is refused");
        assert!(
            stderr.contains("asks to change every setting") && stderr.contains(&device_pub_hex),
            "the refusal names what it asked for and who signed it: {stderr}"
        );
    }
}

tilo_test_env::scenario! {
    /// A forged signature is refused at the `app` installer's own paths in the sentence a person
    /// reads, not with the Fluent key the refusal is named by.
    fn a_forged_package_file_is_refused_in_words;

    phase app_install_with_pinned_says_the_sentence;
    {
        let env = TestEnv::new();
        let (publisher_sk, publisher_pub_hex) = fresh_key();
        let manifest = manifest(&publisher_pub_hex);
        let payload_dir = tempfile::tempdir().unwrap();
        write_payload(payload_dir.path());
        let tapp_path = env.home.path().join("forged.tapp");
        let identity = SigningIdentity::from_signing_key(publisher_sk);
        let packed = pack(payload_dir.path(), &manifest, &identity).expect("pack");
        let mut root = packed.meta.root.clone();
        root.signature = Some([0x5a; 64]);
        let meta = tilo_app_package::PackageMeta::from_root(
            root,
            packed.meta.manifest_bytes.clone(),
            packed.meta.collection_bytes.clone(),
        )
        .unwrap();
        let forged = tilo_app_package::tapp::to_bytes(&meta, Some(&packed)).unwrap();
        std::fs::write(&tapp_path, forged).unwrap();

        let (installed, _stdout, stderr) = env.install(&tapp_path, &["--pinned"]);
        assert!(!installed, "a forged signature is refused");
        assert!(
            stderr.contains("signature doesn't match its publisher's key"),
            "the installer says the sentence: {stderr}"
        );
        assert!(
            !stderr.contains(tilo_app_package::SIGNATURE_REFUSAL_KEY),
            "the installer never prints the bare key: {stderr}"
        );
    }
}
