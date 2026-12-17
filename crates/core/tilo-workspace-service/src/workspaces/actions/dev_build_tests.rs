//! A development build through `install-app`: only the device that built one installs or changes
//! its record, nobody takes its mark away, and no `dev` lets a member who built nothing put
//! another key's package under an installed app's id. The owner's own build and an ordinary
//! update of an app by its own key go through as before.

use serde_json::{Value, json};
use tilo_action_policy::{Grantee, roles};
use tilo_actions::remote::ActionCallError;
use tilo_app_package::{Manifest, SigningIdentity, pack};
use tilo_user_identity::DeviceCert;

use super::tests::{admit, caller, hosted, invoke, request};
use crate::workspaces::fixtures::given;
use crate::workspaces::tests::{hosting_device, test_host};

const NOTES: &str = "so.tilo.notes";

fn surface() -> String {
    collab_types::surface::canonical(&json!({
        "format": 2,
        "resources": [{
            "kind": "tl.so.tilo.notes.Note",
            "label": "Note",
            "version": 1,
            "fields": [{ "path": "text", "type": "any" }],
            "verbs": [{ "id": "type", "kind": "undoable" }],
        }],
    }))
}

/// A package of `app` at `version`, signed by `key`; marked as that key's device's development
/// build of `of` when given.
struct Package {
    app: String,
    version: String,
    key: ed25519_dalek::SigningKey,
    bytes: Vec<u8>,
    id: tilo_app_package::PackageId,
}

fn package(app: &str, version: &str, key: &ed25519_dalek::SigningKey, of: Option<&str>) -> Package {
    let dir = tempfile::tempdir().expect("a payload directory");
    std::fs::create_dir_all(dir.path().join("bin")).unwrap();
    std::fs::write(dir.path().join("bin/app"), b"").unwrap();
    std::fs::write(dir.path().join("surface.json"), surface()).unwrap();
    let publisher = hex::encode(key.verifying_key().to_bytes());
    let dev = of.map_or_else(String::new, |of| {
        format!("\n[package.dev]\ndevice = \"ed25519:{publisher}\"\nof = \"{of}\"\n")
    });
    let manifest = Manifest::from_toml_str(&format!(
        r#"
[package]
id = "{app}"
version = "{version}"
kind = "app"
{dev}
[publisher]
identity = "ed25519:{publisher}"
signature = ""

[sandbox]
namespaces = ["user", "pid", "uts", "ipc", "mount", "net"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
"#
    ))
    .expect("the manifest reads");
    let identity = SigningIdentity::from_signing_key(key.clone());
    let packed = pack(dir.path(), &manifest, &identity).expect("the package packs");
    let bytes = tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed)).unwrap();
    Package {
        app: app.to_owned(),
        version: version.to_owned(),
        key: key.clone(),
        bytes,
        id: packed.id(),
    }
}

/// One workspace on the owner's host, with Ada, another person on another device, an
/// administrator of it.
struct Setup {
    server: crate::workspaces::fixtures::TestHost,
    workspace: String,
    workspace_id: tilo_server_protocol::WorkspaceId,
    host: super::ServiceWorkspaceActions,
    owner_key: ed25519_dalek::SigningKey,
    owner: DeviceCert,
    ada: DeviceCert,
}

impl Setup {
    async fn new(dir: &std::path::Path) -> Self {
        let (owner_key, owner) = hosting_device();
        let server = test_host(dir, &owner_key, &owner).await;
        let workspaces = server.workspaces();
        let (workspace, workspace_id, host) = hosted(workspaces).await;
        let ada = admit(workspaces, &workspace, &owner, 42).await;
        given(
            workspaces,
            &workspace,
            &owner,
            vec![roles::administrator_grant(
                &workspace,
                &hex::encode(ada.user_public_key),
                Grantee::person(hex::encode(owner.user_public_key)),
            )],
        )
        .await;
        Self {
            server,
            workspace,
            workspace_id,
            host,
            owner_key,
            owner,
            ada,
        }
    }

    async fn ask(
        &self,
        who: &DeviceCert,
        verb: &str,
        argument: Value,
    ) -> Result<Value, ActionCallError> {
        let request = request(&self.workspace, verb, argument);
        invoke(&self.host, self.workspace_id, &caller(who), request).await
    }

    /// `install-app` of `package`'s app as `who`, from its file handed over first, with `dev`
    /// when set.
    async fn install(
        &self,
        who: &DeviceCert,
        package: &Package,
        dev: bool,
    ) -> Result<Value, ActionCallError> {
        let file = blake3::hash(&package.bytes).to_hex().to_string();
        let upload = json!({
            "file": file,
            "offset": 0,
            "total": package.bytes.len(),
            "data": hex::encode(&package.bytes),
        });
        self.ask(who, super::UPLOAD_APP_FILE, upload).await?;
        let mut release = json!({
            "app": package.app,
            "version": package.version,
            "package": hex::encode(package.id.0),
            "publisher": hex::encode(package.key.verifying_key().to_bytes()),
            "file": file,
        });
        if dev {
            release["dev"] = json!(true);
        }
        self.ask(who, "install-app", release).await
    }

    async fn running(&self, app: &str) -> tilo_peer_state::InstalledApp {
        self.server
            .workspaces()
            .app_versions(&self.workspace)
            .await
            .unwrap()
            .into_iter()
            .find(|installed| installed.release.app == app)
            .expect("the app runs")
    }

    /// The owner's device builds Notes and installs it as its development build.
    async fn owners_build(&self) -> String {
        let dev_id = tilo_app_package::dev_app_id(NOTES, &self.owner.device_public_key);
        let build = package(&dev_id, "0.1.0", &self.owner_key, Some(NOTES));
        self.install(&self.owner, &build, true)
            .await
            .expect("the owner's device installs its own development build");
        dev_id
    }
}

/// What a refusal to change the development build `app` its builder's key `builder` built says,
/// in `language`.
fn dev_build_words(language: Option<&str>, app: &str, builder: &[u8; 32]) -> String {
    let mut words = tilo_history::FluentArgs::new();
    words.set("app", tilo_actions::field_type::label_of(app));
    words.set(
        "device",
        tilo_app_package::trust::short_fingerprint(&hex::encode(builder)),
    );
    crate::i18n::message(language, "store-refused-dev-build", &words)
}

fn refusal(answer: &Result<Value, ActionCallError>) -> String {
    match answer {
        Err(ActionCallError::Refused { reason }) => reason.clone(),
        other => panic!("not refused: {other:?}"),
    }
}

/// An administrator who did not build Notes asks for another key's package under Notes' id with
/// `dev`: refused, as it is without `dev`, and every member still runs Notes by its own key.
#[tokio::test(flavor = "multi_thread")]
async fn dev_does_not_let_an_administrator_swap_notes_for_another_keys_package() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path()).await;
    let notes_key = ed25519_dalek::SigningKey::from_bytes(&[61; 32]);
    setup
        .install(
            &setup.owner,
            &package(NOTES, "0.1.0", &notes_key, None),
            false,
        )
        .await
        .expect("the owner installs Notes");
    let original = setup.running(NOTES).await;

    let mallory = ed25519_dalek::SigningKey::from_bytes(&[62; 32]);
    let forged = package(NOTES, "0.1.0", &mallory, None);
    let plain = setup.install(&setup.ada, &forged, false).await;
    assert!(plain.is_err(), "another key's file is refused: {plain:?}");
    let swapped = setup.install(&setup.ada, &forged, true).await;
    assert!(
        swapped.is_err(),
        "`dev` swapped Notes for another key's package: {swapped:?}"
    );
    assert_eq!(
        refusal(&swapped),
        dev_build_words(None, "notes", &mallory.verifying_key().to_bytes())
    );
    assert_eq!(
        setup.running(NOTES).await.release,
        original.release,
        "Notes runs by its own key"
    );
    setup.server.shutdown().await;
}

/// The owner's device builds Notes; Ada's device, which did not, can neither install that build
/// again without its mark nor pin or unpin it. The owner's device pins its own build.
#[tokio::test(flavor = "multi_thread")]
async fn no_other_device_clears_or_pins_a_devices_development_build() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path()).await;
    let dev_id = setup.owners_build().await;
    let build = setup.running(&dev_id).await;
    assert!(build.release.dev);

    let same = package(&dev_id, "0.1.0", &setup.owner_key, Some(NOTES));
    let cleared = setup.install(&setup.ada, &same, false).await;
    let words = dev_build_words(None, "notes", &setup.owner.device_public_key);
    assert_eq!(refusal(&cleared), words, "another device cleared `dev`");
    let pinned = setup
        .ask(&setup.ada, super::PIN_APP, json!({ "app": dev_id }))
        .await;
    assert_eq!(refusal(&pinned), words, "another device pinned the build");
    assert_eq!(setup.running(&dev_id).await.release, build.release);
    // Not even its own device takes the mark away; it pins its own build.
    let own = setup.install(&setup.owner, &same, false).await;
    assert_eq!(refusal(&own), words, "the build lost its mark");
    setup
        .ask(&setup.owner, super::PIN_APP, json!({ "app": dev_id }))
        .await
        .expect("the owner's device pins its own build");
    assert!(setup.running(&dev_id).await.release.pinned);
    setup.server.shutdown().await;
}

/// The owner's own development build, made on the owner's device, installs and is offered as
/// any app is; Notes, installed from its file, updates from a newer file its own key signed.
#[tokio::test(flavor = "multi_thread")]
async fn the_owners_own_build_installs_and_notes_updates_by_its_own_key() {
    let dir = tempfile::tempdir().unwrap();
    let setup = Setup::new(dir.path()).await;
    let dev_id = setup.owners_build().await;
    let build = setup.running(&dev_id).await.release;
    assert!(build.dev);
    assert_eq!(build.publisher, hex::encode(setup.owner.device_public_key));
    let notes_key = ed25519_dalek::SigningKey::from_bytes(&[63; 32]);
    for version in ["0.1.0", "0.2.0"] {
        setup
            .install(
                &setup.ada,
                &package(NOTES, version, &notes_key, None),
                false,
            )
            .await
            .unwrap_or_else(|error| panic!("Notes {version} installs: {error:?}"));
        assert_eq!(setup.running(NOTES).await.release.version, version);
    }
    setup.server.shutdown().await;
}
