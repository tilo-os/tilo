//! Paths a sandboxed app can reach, checked by reading them or observing the access
//! failure.
//!
//! These tests start the app under `bwrap`, through the same `launch_with_captured` path
//! the launcher uses, and assert on what a syscall answered inside the sandbox.

use std::path::PathBuf;

use launcher::appdir;
use launcher::manifest::ManifestView;
use launcher::run::{LaunchOptions, launch_with_captured};

use crate::support::{bwrap, isolated_options, manifest, workspacetest_payload};

const PACKAGE: &str = "so.tilo.workspacetest";

/// Run the fixture in `workspace` with `argv`, returning its stdout.
fn launch_in_workspace(data: &DataHome, workspace: Option<&str>, argv: &[&str]) -> String {
    run_in_workspace_with_landlock(data, workspace, argv, false)
}

fn run_in_workspace_with_landlock(
    data: &DataHome,
    workspace: Option<&str>,
    argv: &[&str],
    landlock_enforce: bool,
) -> String {
    run_in_workspace(data, workspace, argv, landlock_enforce, false)
}

/// [`run_in_workspace_with_landlock`], with or without the person's grant of the host's network:
/// a launch with one reads the public trust store, and one without reads none of it.
fn run_in_workspace(
    data: &DataHome,
    workspace: Option<&str>,
    argv: &[&str],
    landlock_enforce: bool,
    network: bool,
) -> String {
    use tilo_action_policy::Grantee;
    use tilo_capabilities::{Access, CapOverride, LaunchGrants, Scope};
    let mut opts = LaunchOptions {
        no_services: true,
        bwrap_bin: Some(bwrap()),
        landlock_enforce,
        sandbox_shim_bin: Some(tilo_test_env::package_binary!("tilo-launcher")),
        workspace_id: workspace.map(str::to_string),
        mode: launcher::run::LaunchMode::Cli {
            command: "workspacetest".to_string(),
            passthrough_argv: argv.iter().map(std::string::ToString::to_string).collect(),
        },
        ..isolated_options(&data.path)
    };
    let mut m = manifest(PACKAGE, "bin/workspacetest", "off");
    if network {
        let caps_file = data.path.join("network-caps.json");
        let grants = LaunchGrants {
            sandbox: [CapOverride::grant(
                Grantee::person("ada"),
                Scope::NetHost("*".to_owned()),
                Access::Write,
            )
            .through(PACKAGE)]
            .into_iter()
            .collect(),
        };
        std::fs::write(
            &caps_file,
            serde_json::to_vec(&grants).expect("encode grants"),
        )
        .expect("write capability file");
        opts.capabilities_path = Some(caps_file);
        "host".clone_into(&mut m.sandbox.net.mode);
    }
    let (status, out) = launch_with_captured(&m, workspacetest_payload(), &opts).expect("launch");
    let text = String::from_utf8_lossy(&out).trim().to_string();
    assert!(
        status.success(),
        "fixture exited {status:?} with stdout {text:?}"
    );
    text
}

/// The host data home a test's launches keep their workspaces tree in, handed to the launcher rather
/// than set in the environment, so these tests run side by side.
struct DataHome {
    _dir: tempfile::TempDir,
    path: PathBuf,
}

impl DataHome {
    fn new() -> Self {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().to_path_buf();
        Self { _dir: dir, path }
    }
}

#[test]
fn fedora_nss_trust_module_resolves_inside_the_app_sandbox() {
    // NSS loads this module dynamically through Fedora's system alternative, so DT_NEEDED checks
    // cannot observe a broken /etc/alternatives link.
    let library = "/usr/lib64/libnssckbi.so";
    let host = std::fs::read(library).expect("Fedora NSS trust module is required");
    assert_eq!(
        &host[..4],
        b"\x7fELF",
        "the host must supply an actual trust module"
    );
    let data = DataHome::new();
    // The module is trust material: a launch reads it with the network grant it is bound for.
    let observed = run_in_workspace(&data, Some("workspace-a"), &["elf", library], true, true);
    assert_eq!(observed, format!("ELF {library} [127, 69, 76, 70]"));
    let unrelated = run_in_workspace(
        &data,
        Some("workspace-a"),
        &["read", "/etc/shadow"],
        true,
        true,
    );
    assert!(
        unrelated.starts_with("ERR "),
        "TLS trust must not expose private host configuration: {unrelated}"
    );
}

/// The public trust store is the network's to read and no one else's: a launch that reaches
/// nothing reads none of it, and even a network launch reads no private key directory.
#[test]
fn the_public_trust_store_is_only_a_network_launchs_to_read() {
    let bundle = "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem";
    if !std::path::Path::new(bundle).exists() {
        return;
    }
    let data = DataHome::new();
    let none = run_in_workspace(&data, Some("workspace-a"), &["read", bundle], true, false);
    assert!(
        none.starts_with("ERR "),
        "a launch with no network grant reads no trust store: {none}"
    );
    let granted = run_in_workspace(&data, Some("workspace-a"), &["read", bundle], true, true);
    assert!(
        granted.starts_with("OK "),
        "a network launch reads the trust store: {granted}"
    );
    let private = run_in_workspace(
        &data,
        Some("workspace-a"),
        &["readdir", "/etc/pki/tls/private"],
        true,
        true,
    );
    assert!(
        private.starts_with("ERR "),
        "a network launch reads no private key directory: {private}"
    );
}

/// Launch the fixture with `grants` written as the compositor's capability file, Landlock enforced, and
/// return its stdout.
fn launch_with_grants(
    data: &DataHome,
    grants: &[(String, tilo_capabilities::Access)],
    argv: &[&str],
) -> String {
    use tilo_action_policy::Grantee;
    use tilo_capabilities::CapOverride;
    use tilo_capabilities::LaunchGrants;
    use tilo_capabilities::Scope;

    let caps_file = data.path.join("caps.json");
    let sandbox = grants
        .iter()
        .map(|(path, verb)| {
            CapOverride::grant(Grantee::person("ada"), Scope::FsPath(path.clone()), *verb)
                .through(PACKAGE)
        })
        .collect();
    let grants = LaunchGrants { sandbox };
    std::fs::write(
        &caps_file,
        serde_json::to_vec(&grants).expect("encode grants"),
    )
    .expect("write capability file");
    let opts = LaunchOptions {
        no_services: true,
        bwrap_bin: Some(bwrap()),
        landlock_enforce: true,
        sandbox_shim_bin: Some(tilo_test_env::package_binary!("tilo-launcher")),
        capabilities_path: Some(caps_file),
        mode: launcher::run::LaunchMode::Cli {
            command: "workspacetest".to_string(),
            passthrough_argv: argv.iter().map(std::string::ToString::to_string).collect(),
        },
        ..isolated_options(&data.path)
    };
    let (status, out) = launch_with_captured(
        &manifest(PACKAGE, "bin/workspacetest", "off"),
        workspacetest_payload(),
        &opts,
    )
    .expect("launch");
    let text = String::from_utf8_lossy(&out).trim().to_string();
    assert!(
        status.success(),
        "fixture exited {status:?} with stdout {text:?}"
    );
    text
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one person's home, probed phase by phase through the production launch"
)]
fn a_home_grant_never_reaches_tilos_private_configuration() {
    use tilo_capabilities::Access;

    // Built before the home is replaced: the fixture compiles with `rustc` from the developer's
    // toolchain, which lives under the real `HOME`.
    let _ = workspacetest_payload();
    let home = tilo_test_env::TestHome::new().expect("temporary home");
    let store = home.config().join("tilo");
    let secret = store.join("identity/secrets/0123abcd.key");
    let vault_key = store.join("accounts/vault/vault.key");
    let attestors = store.join("trusted-attestors.toml");
    let revoked = store.join("revoked-keys.toml");
    for (path, contents) in [
        (&secret, "root-identity-secret"),
        (&vault_key, "vault-key-bytes"),
        (&attestors, "# trusted attestors"),
        (&revoked, "# revoked keys"),
    ] {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("store dir");
        std::fs::write(path, contents).expect("store file");
    }
    let note = home.home().join("Documents/note.txt");
    std::fs::create_dir_all(note.parent().expect("parent")).expect("documents");
    std::fs::write(&note, "my note").expect("note");
    let home_dir = home.home().display().to_string();
    let path = |p: &std::path::Path| p.display().to_string();

    {
        let data = DataHome::new();
        let grant = [(home_dir, Access::Write)];
        let run = |argv: &[&str]| launch_with_grants(&data, &grant, argv);

        // The grant itself works: the person's files read and write.
        assert_eq!(
            run(&["read", &path(&note)]),
            format!("OK {} my note", path(&note))
        );
        let other_config = home.config().join("other-app.toml");
        assert!(
            run(&["writeabs", &path(&other_config), "x = 1"]).starts_with("WROTE "),
            "the rest of ~/.config stays writable under a writable home grant"
        );

        // Tilo's store is an empty directory: no secret, key or trust file.
        assert_eq!(
            run(&["readdir", &path(&store)]),
            format!("OK {}", path(&store)),
            "the private store must read as empty"
        );
        for private in [&secret, &vault_key, &attestors, &revoked] {
            let line = run(&["read", &path(private)]);
            assert!(
                line.starts_with("ERR "),
                "{} must be unreadable under a home grant: {line}",
                private.display()
            );
        }

        // Nor can the app plant a trust root in the store's place: writing it, or moving the real
        // store aside to write one where it was.
        for target in [&attestors, &revoked] {
            let line = run(&["writeabs", &path(target), "planted"]);
            assert!(line.starts_with("ERR "), "{line}");
        }
        let moved_config = home.home().join(".config-moved");
        for (from, to) in [
            (home.config().to_path_buf(), moved_config.clone()),
            (store.clone(), home.home().join("tilo-moved")),
        ] {
            let line = run(&["rename", &path(&from), &path(&to)]);
            assert!(
                line.starts_with("ERR "),
                "{} must not be movable from inside the sandbox: {line}",
                from.display()
            );
        }

        assert_eq!(
            std::fs::read_to_string(&secret).expect("secret"),
            "root-identity-secret"
        );
        assert_eq!(
            std::fs::read_to_string(&attestors).expect("attestors"),
            "# trusted attestors"
        );
        assert_eq!(
            std::fs::read_to_string(&revoked).expect("revoked"),
            "# revoked keys"
        );
        assert!(!moved_config.exists());
        assert_eq!(
            std::fs::read_to_string(&other_config).expect("other config"),
            "x = 1",
            "the write beside the store reached the host"
        );
    }
    {
        let data = DataHome::new();
        let grant = [(path(home.config()), Access::Read)];
        let line = launch_with_grants(&data, &grant, &["read", &path(&secret)]);
        assert!(line.starts_with("ERR "), "{line}");
        let listing = launch_with_grants(&data, &grant, &["readdir", &path(home.config())]);
        assert!(
            listing.starts_with("OK ") && listing.contains("tilo"),
            "the grant still lists ~/.config: {listing}"
        );
    }
    {
        let data = DataHome::new();
        for granted in [path(&store), path(&store.join("identity"))] {
            let grant = [(granted.clone(), Access::Write)];
            let line = launch_with_grants(&data, &grant, &["read", &path(&secret)]);
            assert!(
                line.starts_with("ERR "),
                "a grant on {granted} must bind nothing: {line}"
            );
        }
    }
    {
        let data = DataHome::new();
        let documents = path(note.parent().expect("documents"));
        let grant = [(documents, Access::Write)];
        assert_eq!(
            launch_with_grants(&data, &grant, &["read", &path(&note)]),
            format!("OK {} my note", path(&note))
        );
        let line = launch_with_grants(&data, &grant, &["read", &path(&secret)]);
        assert!(line.starts_with("ERR "), "{line}");
    }
    drop(home);
}

/// The device daemon's profiles under a home (the account's own, and one named apart the way a test
/// or a VM host names it) hold its store, its device's key and, for the one named apart, its native
/// endpoint. An app with the whole home granted reaches none of them, nor the endpoint of the
/// account's own daemon in the runtime directory, nor the session's agent socket beside it: the
/// session trusts a process that is not an app's to ask it for an environment's socket, which holds
/// only while no sandbox binds the runtime directory.
#[test]
fn a_home_grant_never_reaches_the_device_daemons_profiles_or_endpoint() {
    use std::os::unix::net::UnixListener;
    use tilo_capabilities::Access;

    let _ = workspacetest_payload();
    let mut home = tilo_test_env::TestHome::new().expect("temporary home");
    let own = tilo_machine::account_daemon_profile().expect("the home names a profile");
    assert!(own.starts_with(home.home()), "{}", own.display());
    let named = home.home().join("dev/runtime");
    home.env().set(tilo_machine::DAEMON_PROFILE_VAR, &named);
    let endpoint_dir = home.runtime().join("tilo");
    std::fs::create_dir_all(&endpoint_dir).expect("endpoint dir");

    let mut listeners = Vec::new();
    let mut keys = Vec::new();
    let mut endpoints = Vec::new();
    for (profile, sockets) in [(&own, &endpoint_dir), (&named, &named)] {
        let key = profile.join("data/tilo/device/device.key");
        std::fs::create_dir_all(key.parent().expect("parent")).expect("profile");
        std::fs::write(&key, "device-key").expect("key");
        let endpoint = sockets.join(tilo_machine::DAEMON_NATIVE);
        let listener = UnixListener::bind(&endpoint).expect("endpoint");
        listener.set_nonblocking(true).expect("nonblocking");
        listeners.push(listener);
        keys.push(key);
        endpoints.push(endpoint);
    }
    let session = tilo_paths::login::session_dir(Some(home.runtime().into()))
        .expect("the runtime directory names the session's");
    std::fs::create_dir_all(&session).expect("session dir");
    let agent = session.join(tilo_paths::login::AGENT_SOCKET_FILE);
    let listener = UnixListener::bind(&agent).expect("agent socket");
    listener.set_nonblocking(true).expect("nonblocking");
    listeners.push(listener);
    endpoints.push(agent);
    let path = |p: &std::path::Path| p.display().to_string();
    let data = DataHome::new();
    let grant = [(path(home.home()), Access::Write)];
    let run = |argv: &[&str]| launch_with_grants(&data, &grant, argv);

    // The grant itself works.
    let note = home.home().join("note.txt");
    std::fs::write(&note, "my note").expect("note");
    assert_eq!(
        run(&["read", &path(&note)]),
        format!("OK {} my note", path(&note))
    );
    for key in &keys {
        let line = run(&["read", &path(key)]);
        assert!(line.starts_with("ERR "), "{line}");
    }
    for profile in [&own, &named] {
        assert_eq!(
            run(&["readdir", &path(profile)]),
            format!("OK {}", path(profile)),
            "the profile must read as empty"
        );
        let line = run(&["writeabs", &path(&profile.join("planted")), "x"]);
        assert!(line.starts_with("ERR "), "{line}");
    }
    for endpoint in &endpoints {
        let line = run(&["connect", &path(endpoint)]);
        assert!(line.starts_with("ERR "), "{line}");
    }
    for listener in &listeners {
        assert_eq!(
            listener.accept().map(|_| ()).unwrap_err().kind(),
            std::io::ErrorKind::WouldBlock,
            "no connection may reach the daemon from the sandbox"
        );
    }
    drop(home);
}

/// Run the fixture as Settings, the one package the launcher gives parts of the session's
/// configuration, with Landlock enforced as in production.
fn run_as_settings(data: &DataHome, argv: &[&str]) -> String {
    let manifest = ManifestView {
        package_id: "so.tilo.settings".to_string(),
        ..manifest(PACKAGE, "bin/workspacetest", "off")
    };
    let opts = LaunchOptions {
        no_services: true,
        bwrap_bin: Some(bwrap()),
        landlock_enforce: true,
        sandbox_shim_bin: Some(tilo_test_env::package_binary!("tilo-launcher")),
        mode: launcher::run::LaunchMode::Cli {
            command: "workspacetest".to_string(),
            passthrough_argv: argv.iter().map(std::string::ToString::to_string).collect(),
        },
        ..isolated_options(&data.path)
    };
    let (status, out) =
        launch_with_captured(&manifest, workspacetest_payload(), &opts).expect("launch");
    let text = String::from_utf8_lossy(&out).trim().to_string();
    assert!(
        status.success(),
        "fixture exited {status:?} with stdout {text:?}"
    );
    text
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one session configuration, probed phase by phase through the production launch"
)]
fn settings_reaches_only_its_own_parts_of_the_session_configuration() {
    // Built before the home is replaced: the fixture compiles with `rustc` from the developer's
    // toolchain, which lives under the real `HOME`.
    let _ = workspacetest_payload();
    let home = tilo_test_env::TestHome::new().expect("temporary home");
    let host = home.config().join("tilo");
    let attestors = host.join("trusted-attestors.toml");
    let revoked = host.join("revoked-keys.toml");
    let registries = host.join("registries.toml");
    let state = host.join("state.json");
    let settings = home.data().join("so.tilo.settings-device/state.automerge");
    let root_secret = host.join("identity/secrets/0123abcd.key");
    let active = host.join("identity/active");
    let identity_record = host.join("identity/primary.json");
    for (path, contents) in [
        (&root_secret, "root secret"),
        (&active, "primary"),
        (&identity_record, r#"{"schema_version":2}"#),
        (&attestors, "# trusted attestors"),
        (&revoked, "# revoked keys"),
        (&registries, "# registries"),
        (&state, r#"{"workspaces":[]}"#),
        (&settings, r#"{"region":{"units":"metric"}}"#),
    ] {
        std::fs::create_dir_all(path.parent().expect("parent")).expect("config dir");
        std::fs::write(path, contents).expect("config file");
    }
    let config = appdir::SANDBOX_SESSION_CONFIG;
    let data = DataHome::new();
    let run = |argv: &[&str]| run_as_settings(&data, argv);

    for private in [
        "trusted-attestors.toml",
        "revoked-keys.toml",
        "registries.toml",
    ] {
        let line = run(&["read", &format!("{config}/{private}")]);
        assert!(
            line.starts_with("ERR "),
            "{private} must not reach the Settings sandbox: {line}"
        );
    }
    // A trust list written where the session keeps them lands in the app's own directory, never on the
    // host.
    let planted = run(&[
        "writeabs",
        &format!("{config}/trusted-attestors.toml"),
        "planted",
    ]);
    assert!(planted.starts_with("WROTE "), "{planted}");
    assert_eq!(
        std::fs::read_to_string(&attestors).expect("attestors"),
        "# trusted attestors"
    );

    // Phase `the_identity_store_is_not_there`: the root secret, the active selector and the records
    // are the host's, administered behind its identity actions.
    for private in [
        "identity/secrets/0123abcd.key",
        "identity/active",
        "identity/primary.json",
    ] {
        let line = run(&["read", &format!("{config}/{private}")]);
        assert!(
            line.starts_with("ERR "),
            "{private} must not reach the Settings sandbox: {line}"
        );
    }
    let listing = run(&["readdir", &format!("{config}/identity")]);
    assert!(
        listing.starts_with("ERR "),
        "the identity store must not be listable from Settings: {listing}"
    );

    assert_eq!(
        run(&["read", &format!("{config}/state.json")]),
        format!(r#"OK {config}/state.json {{"workspaces":[]}}"#)
    );
    let line = run(&["writeabs", &format!("{config}/state.json"), "{}"]);
    assert!(
        line.starts_with("ERR "),
        "state.json must be read-only: {line}"
    );
    assert_eq!(
        std::fs::read_to_string(&state).expect("state"),
        r#"{"workspaces":[]}"#
    );

    // Phase `the_settings_document_is_not_there`: Settings writes through the shell's settings
    // service, so a write where the session keeps the document never reaches the host's.
    let session = home
        .data()
        .join("so.tilo.settings-device/state.automerge")
        .display()
        .to_string();
    let line = run(&["read", &session]);
    assert!(
        line.starts_with("ERR "),
        "the session's settings document must not reach the Settings sandbox: {line}"
    );
    let _ = run(&["writeabs", &session, r#"{"region":{"units":"imperial"}}"#]);
    assert_eq!(
        std::fs::read_to_string(&settings).expect("settings"),
        r#"{"region":{"units":"metric"}}"#,
        "only the shell writes the settings document"
    );

    // On the host, nothing outside those parts changed.
    for (path, contents) in [
        (&revoked, "# revoked keys"),
        (&registries, "# registries"),
        (&root_secret, "root secret"),
        (&active, "primary"),
        (&identity_record, r#"{"schema_version":2}"#),
    ] {
        assert_eq!(std::fs::read_to_string(path).expect("unchanged"), contents);
    }
    drop(home);
}

tilo_test_env::scenario! {
    fn an_app_sees_its_own_directory_the_read_only_profile_and_no_cgroups;

    phase workspaces_and_apps_cannot_read_each_others_directories;
    {
        {
            let data = DataHome::new();

            let wrote = launch_in_workspace(
                &data,
                Some("workspace-a"),
                &["write", "record.txt", "workspace-A-secret"],
            );
            assert!(
                wrote.starts_with("WROTE "),
                "the app must be able to write in its own directory: {wrote}"
            );

            let host_file = data
                .path
                .join("tilo-workspaces/workspace-a")
                .join(PACKAGE)
                .join("record.txt");
            assert_eq!(
                std::fs::read_to_string(&host_file).expect("record on the host"),
                "workspace-A-secret",
                "the write must have reached workspace A's directory at {}",
                host_file.display()
            );

            let from_b = launch_in_workspace(
                &data,
                Some("workspace-b"),
                &["read", "/run/tilo/app/record.txt"],
            );
            assert_eq!(
                from_b, "ERR /run/tilo/app/record.txt ENOENT",
                "an app in workspace B must not find a record it wrote in workspace A"
            );

            // Nor by naming workspace A's host path — the sandbox has no such path.
            let by_host_path = launch_in_workspace(
                &data,
                Some("workspace-b"),
                &["read", &host_file.display().to_string()],
            );
            assert!(
                by_host_path.starts_with("ERR "),
                "naming the host path must not reach it either: {by_host_path}"
            );

            // The workspace-B directory is genuinely empty of the record, rather than holding a copy the
            // app happened not to open.
            let listing = launch_in_workspace(&data, Some("workspace-b"), &["readdir", "/run/tilo/app"]);
            assert!(
                !listing.contains("record.txt"),
                "workspace B's directory must not contain workspace A's record: {listing}"
            );

            let from_a = launch_in_workspace(
                &data,
                Some("workspace-a"),
                &["read", "/run/tilo/app/record.txt"],
            );
            assert_eq!(
                from_a, "OK /run/tilo/app/record.txt workspace-A-secret",
                "workspace A must still see its own record — otherwise the failure in \
             workspace B proves nothing about workspaces"
            );
        }
        {
            let data = DataHome::new();
            let opts = LaunchOptions {
                no_services: true,
                bwrap_bin: Some(bwrap()),
                workspace_id: None,
                mode: launcher::run::LaunchMode::Cli {
                    command: "workspacetest".to_string(),
                    passthrough_argv: vec![
                        "write".to_string(),
                        "diary.txt".to_string(),
                        "nowhere".to_string(),
                    ],
                },
                ..isolated_options(&data.path)
            };
            let error = launch_with_captured(
                &manifest(PACKAGE, "bin/workspacetest", "off"),
                workspacetest_payload(),
                &opts,
            )
            .expect_err("a launch that names no workspace has no app directory");
            assert!(
                matches!(error, launcher::run::LaunchError::NoWorkspace { .. }),
                "{error}"
            );
        }
        {
            let data = DataHome::new();

            let victim = data
                .path
                .join("tilo-workspaces/workspace-a")
                .join("so.tilo.totp")
                .join("seeds.bin");
            std::fs::create_dir_all(victim.parent().unwrap()).unwrap();
            std::fs::write(&victim, b"totp-seed").unwrap();

            for attempt in [
                victim.display().to_string(),
                "/run/tilo/app/../so.tilo.totp/seeds.bin".to_string(),
                "/run/tilo/../tilo/app/../so.tilo.totp/seeds.bin".to_string(),
            ] {
                let line = launch_in_workspace(&data, Some("workspace-a"), &["read", &attempt]);
                assert!(
                    line.starts_with("ERR "),
                    "another package's state must be unreachable via {attempt}: {line}"
                );
            }

            // The seed is still there — the reads failed, they did not delete it.
            assert_eq!(std::fs::read(&victim).unwrap(), b"totp-seed");
        }
    }

    phase the_sandbox_filesystem_is_the_app_directory_plus_the_read_only_profile;
    {
        {
            let data = DataHome::new();

            for var in [
                "HOME",
                "XDG_DATA_HOME",
                "XDG_CONFIG_HOME",
                "XDG_STATE_HOME",
                "XDG_CACHE_HOME",
                "TILO_APP_DIR",
            ] {
                let line = launch_in_workspace(&data, Some("workspace-a"), &["env", var]);
                let value = line.split_once('=').expect("ENV k=v").1;
                assert!(
                    value.starts_with(appdir::SANDBOX_APP_DIR),
                    "{var} is {value:?}, outside {}",
                    appdir::SANDBOX_APP_DIR
                );
            }

            // `cli::standalone_state_dir` is `$XDG_DATA_HOME/<package id>`.
            let wrote = launch_in_workspace(
                &data,
                Some("workspace-a"),
                &[
                    "write",
                    &format!(".local/share/{PACKAGE}/state.bin"),
                    "app-state",
                ],
            );
            assert!(wrote.starts_with("WROTE "), "{wrote}");
            let host = data
                .path
                .join("tilo-workspaces/workspace-a")
                .join(PACKAGE)
                .join(".local/share")
                .join(PACKAGE)
                .join("state.bin");
            assert_eq!(
                std::fs::read_to_string(&host).expect("state on the host"),
                "app-state",
                "standalone_state_dir must resolve inside the workspace at {}",
                host.display()
            );
        }
        {
            let data = DataHome::new();

            // Outside the profile: the user's own files, the shadow file, the collaborative mount, the
            // host's programs.
            let real_home = std::env::var("HOME").expect("HOME is set for the test process");
            let outside_the_profile: Vec<String> = [
                "/etc/shadow".to_string(),
                "/var/workspace".to_string(),
                "/usr/bin/env".to_string(),
                "/root".to_string(),
                "/home".to_string(),
                real_home.clone(),
                format!("{real_home}/.ssh"),
                format!("{real_home}/.local/share"),
            ]
            .into();
            for outside in &outside_the_profile {
                let line = launch_in_workspace(&data, Some("workspace-a"), &["read", outside]);
                assert!(
                    line.starts_with("ERR "),
                    "{outside} must not be readable without a capability: {line}"
                );
            }

            // The account file is generated sandbox data, not a bind of the host database.
            let host_accounts = std::fs::read("/etc/passwd").expect("host account database");
            let (uid, gid) = (
                rustix::process::geteuid().as_raw(),
                rustix::process::getegid().as_raw(),
            );
            let expected_account = format!(
                "OK /etc/passwd app:x:{uid}:{gid}:Sandbox application:/run/tilo/app:/sbin/nologin"
            );
            let account = launch_in_workspace(&data, Some("workspace-a"), &["read", "/etc/passwd"]);
            assert_eq!(
                account, expected_account,
                "only the synthetic account is visible"
            );
            let write = launch_in_workspace(
                &data,
                Some("workspace-a"),
                &["writeabs", "/etc/passwd", "owned"],
            );
            assert!(
                write.starts_with("ERR "),
                "the synthetic account is read-only: {write}"
            );
            assert_eq!(
                launch_in_workspace(&data, Some("workspace-a"), &["read", "/etc/passwd"]),
                expected_account,
                "the denied write must not change sandbox account bytes"
            );
            assert!(
                std::fs::read("/etc/passwd").expect("host account database after launch")
                    == host_accounts,
                "sandbox account access must not modify the host database"
            );

            // Inside the profile: readable.
            let read = launch_in_workspace(&data, Some("workspace-a"), &["readdir", "/usr/share/fonts"]);
            assert!(
                read.starts_with("OK "),
                "the profile must actually deliver fonts: {read}"
            );

            // And not writable: an app that could rewrite `/etc/ld.so.cache` would choose what every later
            // launch loads, and one that could drop a font file could do it for every other app on the
            // machine.
            for target in [
                "/usr/share/fonts/tilo-confinement-probe",
                "/etc/ld.so.cache",
                "/usr/lib64/tilo-confinement-probe.so",
            ] {
                let line = launch_in_workspace(&data, Some("workspace-a"), &["writeabs", target, "owned"]);
                assert!(
                    line.starts_with("ERR "),
                    "{target} must not be writable: {line}"
                );
                assert!(
                    !std::path::Path::new(target)
                        .metadata()
                        .is_ok_and(|m| m.len() == 5),
                    "{target} was actually modified on the host"
                );
            }

            // The app's own directory is writable, so the failures above are the read-only mount, not a
            // fixture that can't write at all.
            let ok = launch_in_workspace(
                &data,
                Some("workspace-a"),
                &["writeabs", "/run/tilo/app/probe", "owned"],
            );
            assert!(
                ok.starts_with("WROTE "),
                "the app's own directory must be writable: {ok}"
            );
        }
    }

    phase an_app_can_neither_see_nor_reach_the_cgroup_hierarchy;
    // An app's cgroup is out of its reach: its own place is the root of its cgroup namespace, the
    // hierarchy (every app's cgroup, named by app, with its counters) is hidden behind an empty read-only
    // directory, and no other cgroupfs can be mounted to reach it.
    {
        let data = DataHome::new();
        let run = |argv: &[&str]| launch_in_workspace(&data, Some("workspace-a"), argv);
        assert_eq!(
            run(&["read", "/proc/self/cgroup"]),
            "OK /proc/self/cgroup 0::/",
            "the app sees its own cgroup as the root of its namespace"
        );
        assert_eq!(
            run(&["readdir", "/sys/fs/cgroup"]),
            "OK /sys/fs/cgroup",
            "no other app's cgroup, and no tree, is visible"
        );
        assert_eq!(
            run(&["writeabs", "/sys/fs/cgroup/cgroup.procs", "0"]),
            "ERR /sys/fs/cgroup/cgroup.procs EROFS"
        );
        assert_eq!(
            run(&["mkdir", "/sys/fs/cgroup/escape"]),
            "ERR /sys/fs/cgroup/escape EROFS"
        );
        // Neither a fresh cgroup2 mount nor a remount of the hidden one.
        assert_eq!(
            run(&["mount", "cgroup2", "/tmp/cgroup"]),
            "ERR /tmp/cgroup EPERM"
        );
        assert_eq!(
            run(&["mount", "cgroup2", "/sys/fs/cgroup"]),
            "ERR /sys/fs/cgroup EPERM"
        );
    }
}
