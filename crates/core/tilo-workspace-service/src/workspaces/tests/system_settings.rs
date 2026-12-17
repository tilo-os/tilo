//! The system's settings are changed by the Settings the system ships and by no other app:
//! installing a package that asks to change every setting (`settings.system`) gives it a grant
//! over the system's settings sections only when the system lists its publisher as its own, and
//! is refused otherwise.

use serde_json::json;
use tilo_actions::remote::ReceiptStatus;
use tilo_app_package::{Manifest, SigningIdentity, pack, pack_dev};

use super::super::fixtures;

/// `app`'s package, published by `key`, asking to change every setting: the `.tapp` a person
/// installs and its root.
fn settings_package(
    app: &str,
    key: &ed25519_dalek::SigningKey,
) -> (Vec<u8>, tilo_app_package::PackageId) {
    packed_settings(app, key, false)
}

/// `app`'s package as [`settings_package`] makes it, or, when `dev`, the development build of it
/// the device whose key is `key` marks, packs and signs: run as `<app>.dev.<device>`.
fn packed_settings(
    app: &str,
    key: &ed25519_dalek::SigningKey,
    dev: bool,
) -> (Vec<u8>, tilo_app_package::PackageId) {
    packed_app(
        app,
        key,
        dev,
        "mode = \"off\"",
        "required = [\"settings.system\"]",
    )
}

fn packed_app(
    app: &str,
    key: &ed25519_dalek::SigningKey,
    dev: bool,
    network: &str,
    capabilities: &str,
) -> (Vec<u8>, tilo_app_package::PackageId) {
    let dir = tempfile::tempdir().expect("a payload directory");
    std::fs::create_dir_all(dir.path().join("bin")).expect("the payload's bin");
    std::fs::write(dir.path().join("bin/app"), b"").expect("the payload's program");
    let manifest = Manifest::from_toml_str(&format!(
        r#"
[package]
id = "{app}"
version = "0.1.0"
kind = "app"

[publisher]
identity = "ed25519:{}"
signature = ""

[sandbox]
namespaces = ["user", "pid", "uts", "ipc", "mount", "net"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
{network}

[capabilities]
{capabilities}

[entrypoint]
bin = "bin/app"
"#,
        hex::encode(key.verifying_key().to_bytes())
    ))
    .expect("the manifest reads");
    let identity = SigningIdentity::from_signing_key(key.clone());
    let packed = if dev {
        pack_dev(dir.path(), &manifest, app, &identity)
    } else {
        pack(dir.path(), &manifest, &identity)
    }
    .expect("the package packs");
    let bytes =
        tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed)).expect("the package writes");
    (bytes, packed.id())
}

/// The grants over the system's settings `policy` keeps for `app`.
fn grants(
    policy: &tilo_action_policy::WorkspacePolicy,
    app: &str,
) -> Vec<tilo_action_policy::Grant> {
    let id = tilo_action_policy::roles::app_settings_grant_id(app);
    policy
        .grants
        .iter()
        .filter(|grant| grant.id == id)
        .cloned()
        .collect()
}

/// `workspace`'s policy as its host decides by it now.
async fn policy(
    workspaces: &super::super::Workspaces,
    workspace: &str,
) -> tilo_action_policy::WorkspacePolicy {
    workspaces
        .policy_of(workspace)
        .await
        .expect("the workspace's policy reads")
}

/// Installing a package that asks to change every setting: refused when the system does not list
/// its publisher, with a grant over the system's settings sections, and those alone, when it
/// does; uninstalling takes the grant away.
#[tokio::test(flavor = "multi_thread")]
async fn only_the_systems_settings_changes_the_systems_settings() {
    let state = tempfile::tempdir().expect("a state directory");
    let system = state.path().join("system");
    std::fs::create_dir_all(&system).expect("the system store");
    let ours = ed25519_dalek::SigningKey::from_bytes(&[7; 32]);
    let theirs = ed25519_dalek::SigningKey::from_bytes(&[8; 32]);
    std::fs::write(
        system.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
        format!("{}\n", hex::encode(ours.verifying_key().to_bytes())),
    )
    .expect("the system's publishers");
    // The test is the device daemon here: it installs, and so reads the system's publishers.
    package_store::system_settings::keep_the_device_stores();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_APPS_SYSTEM_DIR", &system);
    let (serving, _device, created, _invitation) =
        fixtures::shared(state.path(), "Settings", 62).await;
    let workspace = created.workspace.clone();
    let workspaces = serving.workspaces().clone();
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(workspace.as_str());
    let install = |app: &str, key: &ed25519_dalek::SigningKey| {
        let (bytes, id) = settings_package(app, key);
        let file = workspaces
            .keep_app_file(workspace.as_str(), &bytes)
            .expect("the workspace's host keeps the package file");
        fixtures::request(
            workspace.as_str(),
            "install-app",
            json!({
                "app": app,
                "version": "0.1.0",
                "package": hex::encode(id.0),
                "publisher": hex::encode(key.verifying_key().to_bytes()),
                "file": file,
            }),
        )
    };

    // Another publisher's app asking for every setting is refused, saying why.
    let refused = workspaces
        .providers()
        .invoke(&caller, install("org.example.tweaks", &theirs))
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers");
    let refusal = format!("{refused:?}");
    assert!(
        refusal.contains("asks to change every setting")
            && refusal.contains(&hex::encode(theirs.verifying_key().to_bytes())),
        "the install is refused, naming what it asked for and who signed it: {refusal}"
    );
    let kept = policy(&workspaces, workspace.as_str()).await;
    assert!(
        grants(&kept, "org.example.tweaks").is_empty(),
        "the refused app holds nothing over the system's settings"
    );

    // The system's own Settings gets the grant, over the settings sections and nothing else.
    let receipt = workspaces
        .providers()
        .invoke(&caller, install("so.tilo.settings", &ours))
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers")
        .expect("the workspace takes the install");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the install completes: {:?}",
        receipt.status
    );
    let kept = policy(&workspaces, workspace.as_str()).await;
    let held = grants(&kept, "so.tilo.settings");
    assert_eq!(
        held.iter()
            .map(|grant| grant.node.to_string())
            .collect::<Vec<_>>(),
        [tilo_action_policy::TreePath::workspace(workspace.as_str())
            .app(tilo_action_policy::roles::SYSTEM_SETTINGS)
            .to_string()],
        "Settings holds the system's settings sections, and only those"
    );

    // Uninstalling it takes the grant away.
    let uninstall = fixtures::request(
        workspace.as_str(),
        "uninstall-app",
        json!({ "app": "so.tilo.settings" }),
    );
    workspaces
        .providers()
        .invoke(&caller, uninstall)
        .expect("the device answers its workspace's uninstall")
        .await
        .expect("the uninstall answers")
        .expect("the workspace takes the uninstall");
    let kept = policy(&workspaces, workspace.as_str()).await;
    assert!(
        grants(&kept, "so.tilo.settings").is_empty(),
        "an uninstalled Settings holds nothing over the system's settings"
    );
    drop(env);
}

/// A development build of the system's Settings, which a development state's own device signed,
/// gets the system Settings' grant under its own id, and that grant alone; one another device
/// signed gets nothing, and neither holds its own records.
#[tokio::test(flavor = "multi_thread")]
async fn a_development_build_of_settings_gets_settings_grant_in_a_development_state() {
    let state = tempfile::tempdir().expect("a state directory");
    let system = state.path().join("system");
    std::fs::create_dir_all(&system).expect("the system store");
    let image = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    std::fs::write(
        system.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
        format!("{}\n", hex::encode(image.verifying_key().to_bytes())),
    )
    .expect("the system's publishers");
    package_store::system_settings::keep_the_device_stores();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_APPS_SYSTEM_DIR", &system);
    // This development state's device, as its daemon lists it when it starts serving: the
    // device its workspace's service runs on, which signs its own builds.
    let (device, cert) = fixtures::hosting_device();
    let serving = fixtures::test_host(state.path(), &device, &cert).await;
    let workspaces = serving.workspaces().clone();
    let workspace = workspaces.create("Settings dev").await.unwrap().workspace;
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(workspace.as_str());
    let device_key = device.verifying_key().to_bytes();
    assert!(
        package_store::system_settings::list_dev_device(device_key),
        "a test build is a development build"
    );
    tilo_peer_state::admit_dev_builds_of(device_key);
    let install = |key: &ed25519_dalek::SigningKey| {
        let (bytes, id) = packed_settings("so.tilo.settings", key, true);
        let file = workspaces
            .keep_app_file(workspace.as_str(), &bytes)
            .expect("the workspace's host keeps the package file");
        let app = tilo_app_package::manifest::dev_app_id(
            "so.tilo.settings",
            &key.verifying_key().to_bytes(),
        );
        let request = fixtures::request(
            workspace.as_str(),
            "install-app",
            json!({
                "app": app,
                "version": "0.1.0",
                "package": hex::encode(id.0),
                "publisher": hex::encode(key.verifying_key().to_bytes()),
                "file": file,
                "dev": true,
            }),
        );
        (app, request)
    };

    let (ours, request) = install(&device);
    workspaces
        .providers()
        .invoke(&caller, request)
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers")
        .expect("the workspace takes the development build");
    let kept = policy(&workspaces, workspace.as_str()).await;
    let held = grants(&kept, &ours);
    assert_eq!(
        held.iter()
            .map(|grant| (grant.node.to_string(), grant.kinds))
            .collect::<Vec<_>>(),
        [(
            tilo_action_policy::TreePath::workspace(workspace.as_str())
                .app(tilo_action_policy::roles::SYSTEM_SETTINGS)
                .to_string(),
            tilo_action_types::KindSet::READ_UNDOABLE
        )],
        "the development build holds exactly the system Settings' grant, under its own id"
    );
    let records = tilo_action_policy::roles::app_records_grant_id(&ours);
    assert!(
        !kept.grants.iter().any(|grant| grant.id == records),
        "a development build holds none of its own records"
    );

    // A development build another device signed is not this device's to install, and gets
    // nothing.
    let stranger = ed25519_dalek::SigningKey::from_bytes(&[11; 32]);
    let (theirs, request) = install(&stranger);
    let answered = workspaces
        .providers()
        .invoke(&caller, request)
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers");
    assert!(
        answered.is_err(),
        "another device's build installed: {answered:?}"
    );
    let kept = policy(&workspaces, workspace.as_str()).await;
    assert!(
        grants(&kept, &theirs).is_empty(),
        "another device's development build holds nothing over the system's settings"
    );
    drop(env);
}

#[tokio::test(flavor = "multi_thread")]
async fn only_signed_default_apps_receive_their_declared_sites() {
    use tilo_capabilities::Scope;
    let state = tempfile::tempdir().unwrap();
    let system = state.path().join("system");
    std::fs::create_dir_all(&system).unwrap();
    let ours = ed25519_dalek::SigningKey::from_bytes(&[31; 32]);
    let other = ed25519_dalek::SigningKey::from_bytes(&[32; 32]);
    std::fs::write(
        system.join(package_store::system_settings::SYSTEM_APP_PUBLISHERS_FILE),
        hex::encode(ours.verifying_key().to_bytes()),
    )
    .unwrap();
    package_store::system_settings::keep_the_device_stores();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.set("TILO_APPS_SYSTEM_DIR", &system);
    let (serving, _, created, _) = fixtures::shared(state.path(), "Library", 63).await;
    let workspace = created.workspace.as_str();
    let service = serving.workspaces().clone();
    let caller = fixtures::caller(service.device_cert()).in_workspace(workspace);
    let hosted = service.workspace(workspace).await.unwrap();
    let sites = r#"mode = "allowlist"
hosts = ["gutendex.com", "www.gutenberg.org", "gutenberg.org"]"#;
    let install = |app: &str, signer: &ed25519_dalek::SigningKey, net: &str| {
        let (bytes, id) = packed_app(app, signer, false, net, "required = []");
        let file = service.keep_app_file(workspace, &bytes).unwrap();
        fixtures::request(
            workspace,
            "install-app",
            json!({
                "app": app, "version": "0.1.0", "package": hex::encode(id.0),
                "publisher": hex::encode(signer.verifying_key().to_bytes()), "file": file,
            }),
        )
    };
    for request in [
        install("so.tilo.ebook", &ours, sites),
        install("so.tilo.mail", &other, sites),
        install("org.example.viewer", &ours, sites),
        install("so.tilo.maps", &ours, r#"mode = "host""#),
    ] {
        let receipt = service
            .providers()
            .invoke(&caller, request)
            .unwrap()
            .await
            .unwrap()
            .unwrap();
        assert!(
            matches!(receipt.status, ReceiptStatus::Completed { .. }),
            "{receipt:?}"
        );
    }
    let caps = hosted
        .lock()
        .await
        .peer()
        .governance()
        .member_sandbox()
        .unwrap();
    assert_eq!(caps.len(), 3);
    for host in ["gutendex.com", "www.gutenberg.org", "gutenberg.org"] {
        assert!(
            caps.iter()
                .any(|c| c.names_app("so.tilo.ebook") && c.scope == Scope::NetHost(host.into()))
        );
    }
    let uninstall = fixtures::request(workspace, "uninstall-app", json!({"app":"so.tilo.ebook"}));
    service
        .providers()
        .invoke(&caller, uninstall)
        .unwrap()
        .await
        .unwrap()
        .unwrap();
    assert!(
        hosted
            .lock()
            .await
            .peer()
            .governance()
            .member_sandbox()
            .unwrap()
            .is_empty()
    );
}
