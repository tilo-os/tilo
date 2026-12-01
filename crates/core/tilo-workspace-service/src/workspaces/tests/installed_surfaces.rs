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

/// The workspace's install of `bytes`, a package of `app` that `key` signed, as `app install
/// FILE` asks it, whatever the person answered about its publisher: the file handed over and an
/// ordinary install of it. Its refusal's reason when it is refused.
async fn install_file(
    workspaces: &crate::workspaces::Workspaces,
    workspace: &str,
    app: &str,
    key: &ed25519_dalek::SigningKey,
    (bytes, id): &(Vec<u8>, tilo_app_package::PackageId),
) -> Result<(), String> {
    let file = workspaces
        .keep_app_file(workspace, bytes)
        .expect("the workspace's host keeps the package file");
    let release = json!({
        "app": app,
        "version": "0.1.0",
        "package": hex::encode(id.0),
        "publisher": hex::encode(key.verifying_key().to_bytes()),
        "file": file,
    });
    let request = fixtures::request(workspace, "install-app", release);
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(workspace);
    let receipt = workspaces
        .providers()
        .invoke(&caller, request)
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers")
        .map_err(|refused| refused.said())?;
    match receipt.status {
        ReceiptStatus::Completed { .. } => Ok(()),
        ReceiptStatus::Rejected { error } => Err(error.said()),
        other => panic!("the install settles: {other:?}"),
    }
}

/// A package file signed by a key nobody vouches for, installed as `app install FILE --yes`
/// installs it, is an ordinary app: the workspace gives it its own records, so it saves them by
/// itself, and nothing of another app's. A file another key signed is another app under the
/// same name, and never replaces it; the refusal names both keys and what to do.
#[tokio::test(flavor = "multi_thread")]
async fn a_self_signed_file_keeps_its_own_records_and_only_its_key_updates_it() {
    use tilo_action_policy::{Answer, Authority, Context, TreePath, roles};
    let state = tempfile::tempdir().expect("a state directory");
    let (serving, _device, created, _invitation) =
        fixtures::shared(state.path(), "Handed a file", 62).await;
    let workspace = created.workspace.as_str().to_owned();
    let workspaces = serving.workspaces().clone();
    let app = "test.handed";
    let surface = |version: u32| {
        collab_types::surface::canonical(&json!({
            "format": 2,
            "resources": [{
                "kind": "tl.test.handed.Note",
                "label": "Note",
                "version": version,
                "fields": [{ "path": "text", "type": "any" }],
                "verbs": [{ "id": "type", "kind": "undoable" }],
            }],
        }))
    };
    let maker = ed25519_dalek::SigningKey::from_bytes(&[21; 32]);
    install_file(
        &workspaces,
        &workspace,
        app,
        &maker,
        &package(app, &maker, surface(1).as_bytes()),
    )
    .await
    .expect("the workspace installs a self-signed file");

    let running = workspaces
        .app_versions(&workspace)
        .await
        .expect("the versions the workspace runs read")
        .into_iter()
        .find(|installed| installed.release.app == app)
        .expect("the version is recorded");
    assert!(
        !running.release.dev,
        "a handed file is no development build"
    );
    // The Apps page lists it from an unverified publisher, by its key's fingerprint, judged now.
    assert_listed_unverified(&workspaces, &workspace, app, &maker).await;
    let policy = workspaces
        .policy_of(&workspace)
        .await
        .expect("the workspace's policy is held here");
    let now = Context::at_time(tilo_clock::wall());
    assert!(
        roles::app_keeps_its_records(&policy, app, &now),
        "the app saves its own records by itself"
    );
    let acting = tilo_member_types::Acting::by_app(app);
    let by_itself = Authority::of_acting(&acting, &policy, &[]);
    let another = TreePath::workspace(&workspace).app("so.tilo.notes");
    assert_ne!(
        by_itself
            .decide(&another, tilo_action_types::ActionKind::Undoable, &now)
            .answer,
        Answer::Allow,
        "it writes nothing of another app's"
    );

    // Another key signs a package of the same app: refused, saying both keys and what to do.
    let stranger = ed25519_dalek::SigningKey::from_bytes(&[22; 32]);
    let refused = install_file(
        &workspaces,
        &workspace,
        app,
        &stranger,
        &package(app, &stranger, surface(1).as_bytes()),
    )
    .await
    .expect_err("another key's file never replaces the app");
    let short = |key: &ed25519_dalek::SigningKey| {
        tilo_app_package::trust::short_fingerprint(&hex::encode(key.verifying_key().to_bytes()))
    };
    assert!(
        refused.contains(&short(&stranger))
            && refused.contains(&short(&maker))
            && refused.contains("uninstall"),
        "{refused}"
    );
    let kept = workspaces
        .app_versions(&workspace)
        .await
        .expect("the versions the workspace runs read")
        .into_iter()
        .find(|installed| installed.release.app == app)
        .expect("the app still runs");
    assert_eq!(kept.release.package, running.release.package);

    // Its own key's next build updates it.
    install_file(
        &workspaces,
        &workspace,
        app,
        &maker,
        &package(app, &maker, surface(2).as_bytes()),
    )
    .await
    .expect("the same key's update installs");
}

/// The Apps page's listing names `app` as from an unverified publisher, by `key`'s fingerprint.
async fn assert_listed_unverified(
    workspaces: &crate::workspaces::Workspaces,
    workspace: &str,
    app: &str,
    key: &ed25519_dalek::SigningKey,
) {
    let listed = workspaces
        .installed_listing(workspace)
        .await
        .expect("the workspace lists its apps");
    let row = listed["apps"]
        .as_array()
        .and_then(|apps| apps.iter().find(|row| row["app"] == app))
        .cloned()
        .expect("the app is listed");
    assert_eq!(row["verified"], false, "{row}");
    assert_eq!(
        row["key"],
        tilo_app_package::trust::short_fingerprint(&hex::encode(key.verifying_key().to_bytes())),
        "{row}"
    );
}
