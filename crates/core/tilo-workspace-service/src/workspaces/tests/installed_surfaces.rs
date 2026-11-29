//! An install that hands the host a package file and names no surface, as a server or a test
//! hands one over: the version it records must still declare the package's types, or every write
//! of its app — its root, its window — is refused with `Undeclared`.

use serde_json::json;
use tilo_actions::remote::ReceiptStatus;
use tilo_app_package::{Manifest, SigningIdentity, pack};

use super::super::fixtures;

/// `app`'s package, published by `key`, carrying `surface` as its `surface.json`: the `.tapp` a
/// person installs and the app it names.
fn package(
    app: &str,
    key: &ed25519_dalek::SigningKey,
    surface: &[u8],
) -> (Vec<u8>, tilo_app_package::PackageId) {
    let dir = tempfile::tempdir().expect("a payload directory");
    std::fs::create_dir_all(dir.path().join("bin")).expect("the payload's bin");
    std::fs::write(dir.path().join("bin/app"), b"").expect("the payload's program");
    std::fs::write(dir.path().join("surface.json"), surface).expect("the payload's surface");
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
mode = "off"

[entrypoint]
bin = "bin/app"
"#,
        hex::encode(key.verifying_key().to_bytes())
    ))
    .expect("the manifest reads");
    let identity = SigningIdentity::from_signing_key(key.clone());
    let packed = pack(dir.path(), &manifest, &identity).expect("the package packs");
    let bytes =
        tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed)).expect("the package writes");
    (bytes, packed.id())
}

/// An install names no surface and hands the host a package file: the version the workspace
/// records names the surface that file carries, and its bytes are kept, so the store opened
/// after the install judges the app's writes by its types rather than refusing them as
/// undeclared.
#[tokio::test(flavor = "multi_thread")]
async fn an_install_that_names_no_surface_runs_the_packages_types() {
    let state = tempfile::tempdir().expect("a state directory");
    let (serving, _device, created, _invitation) =
        fixtures::shared(state.path(), "Installing", 61).await;
    let workspace = created.workspace.clone();
    let workspaces = serving.workspaces().clone();
    let key = ed25519_dalek::SigningKey::from_bytes(&[9; 32]);
    let app = "test.installed";
    let surface = collab_types::surface::canonical(&json!({
        "format": 2,
        "resources": [{
            "kind": "tl.test.installed.Carried",
            "label": "Record",
            "version": 1,
            "fields": [{ "path": "value", "type": "any" }],
            "verbs": [{ "id": "type", "kind": "undoable" }],
        }],
    }));
    let (bytes, id) = package(app, &key, surface.as_bytes());
    let file = workspaces
        .keep_app_file(workspace.as_str(), &bytes)
        .expect("the workspace's host keeps the package file");
    // What a server or a test hands over: the version, its package and the file, and no
    // surface named.
    let release = json!({
        "app": app,
        "version": "0.1.0",
        "package": hex::encode(id.0),
        "publisher": hex::encode(key.verifying_key().to_bytes()),
        "file": file,
        "dev": false,
    });
    let request = fixtures::request(workspace.as_str(), "install-app", release);
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(workspace.as_str());
    let receipt = workspaces
        .providers()
        .invoke(&caller, request)
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers")
        .expect("the workspace takes the install");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the install completes: {:?}",
        receipt.status
    );
    let installed = workspaces
        .app_versions(workspace.as_str())
        .await
        .expect("the versions the workspace runs read")
        .into_iter()
        .find(|installed| installed.release.app == app)
        .expect("the version is recorded");
    let carried = blake3::hash(surface.as_bytes()).to_hex().to_string();
    assert_eq!(
        installed.release.surface, carried,
        "the version names the surface its package file carries"
    );
    assert_eq!(
        crate::surfaces::read(&carried).as_deref(),
        Some(surface.as_bytes()),
        "the surface's bytes are kept, so a store opened now declares the app's types"
    );
}
