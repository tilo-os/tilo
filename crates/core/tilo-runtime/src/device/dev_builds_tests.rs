use std::sync::Arc;

use tilo_action_policy::{Answer, Authority, Change, Context, TreePath};
use tilo_action_types::ActionKind;
use tilo_actions::remote::{ActionCallError, Caller, ReceiptStatus, WORKSPACE_GOVERNANCE_PROVIDER};
use tilo_app_package::{Manifest, SigningIdentity};
use tilo_desktop_model::WorkspaceId;
use tilo_workspace_service::workspaces::person_workspace;
use tilo_workspace_service::workspaces::person_workspace::devices::{DEVICES, Devices};

use super::{DevBuilds, refusal};
use crate::device::workspaces::ServiceWorkspaces;

/// The app a development build is built of.
pub(in crate::device) const OF: &str = "org.example.notes";

/// A development build of [`OF`] as a device signing with `device` packs one: its `.tapp`.
pub(in crate::device) fn dev_build(device: &SigningIdentity) -> Vec<u8> {
    let directory = tempfile::tempdir().unwrap();
    let payload = directory.path().join("payload");
    std::fs::create_dir_all(payload.join("bin")).unwrap();
    std::fs::write(payload.join("bin/app"), b"program").unwrap();
    let key = hex::encode(device.public_key_bytes());
    let manifest = Manifest::from_toml_str(&format!(
        r#"[package]
id = "{OF}"
version = "0.1.0"
kind = "app"

[publisher]
identity = "ed25519:{key}"
signature = ""

[sandbox]
namespaces = ["user"]
seccomp = "tilo-default"
landlock = "strict"

[sandbox.net]
mode = "off"

[entrypoint]
bin = "bin/app"
type = "gui"
"#
    ))
    .unwrap();
    let packed = tilo_app_package::pack_dev(&payload, &manifest, OF, device).unwrap();
    tilo_app_package::tapp::to_bytes(&packed.meta, Some(&packed)).unwrap()
}

/// Whether `app`, acting by itself, may change its own records in `workspace` as the
/// workspace's grants stand now: the decision a write it makes there is admitted by.
fn keeps_records(workspaces: &ServiceWorkspaces, workspace: WorkspaceId, app: &str) -> bool {
    let Some(policy) = workspaces.policy_of(workspace)() else {
        return false;
    };
    Authority::of_acting(&tilo_actions::Acting::by_app(app), &policy, &[])
        .decide(
            &TreePath::workspace(workspace.to_string()).app(app),
            ActionKind::Undoable,
            &Context::at_time(tilo_clock::wall()),
        )
        .answer
        == Answer::Allow
}

/// The workspace's uninstall of `app`, asked as the device's person.
fn uninstall(workspaces: &ServiceWorkspaces, workspace: &str, app: &str) {
    let tree = workspaces
        .copies()
        .providers()
        .get(WORKSPACE_GOVERNANCE_PROVIDER)
        .unwrap();
    let cert = workspaces.device_cert();
    let person =
        Caller::authenticated(cert.user_public_key, cert.device_public_key).in_workspace(workspace);
    let request = tilo_workspace_service::workspaces::fixtures::request(
        workspace,
        "uninstall-app",
        serde_json::json!({ "app": app }),
    );
    let receipt = tree
        .answers
        .invoke(&person, request)
        .wait_timeout(std::time::Duration::from_secs(60))
        .ok()
        .flatten()
        .expect("the workspace answers")
        .expect("the person may uninstall it");
    assert!(
        matches!(receipt.status, ReceiptStatus::Completed { .. }),
        "the person uninstalls it: {:?}",
        receipt.status
    );
}

/// A device's development build installed in the workspace its person's services serve is an
/// untrusted package: the install hands it nothing, and only the person's consent gives it its
/// own records, apart from the app it is a build of. Members find it among the workspace's apps,
/// marked as a development build and published by the device that signed it; uninstalling it
/// takes its records back; and another workspace the device keeps knows nothing of it.
#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the workspaces and their service stay up until the test ends"
)]
fn a_development_build_is_installed_with_no_grant_until_its_person_consents() {
    let placed = WorkspaceId::new();
    let other = WorkspaceId::new();
    // A person's own device, its key service running: the workspace's apps are records of its
    // store, sealed with the workspace's keys.
    let (workspaces, _directory, key, _cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_hosting_person(placed))
        .unwrap();
    tilo_rt::app()
        .block_on(workspaces.found(other, "Elsewhere"))
        .unwrap()
        .unwrap();
    // The build is signed by the device the workspace's service runs on, as a device signs its
    // own builds: only that device installs or changes a build's record.
    let device = SigningIdentity::from_signing_key(key);
    let dev = tilo_app_package::dev_app_id(OF, &device.public_key_bytes());
    // This process stands in for the daemon that runs the build's device: it says the development
    // builds that device signs are its own, as a development state's start does.
    tilo_peer_state::admit_dev_builds_of(device.public_key_bytes());
    let workspace = placed.to_string();
    assert!(
        !keeps_records(&workspaces, placed, &dev),
        "a build installed on the device alone keeps no records in the workspace"
    );

    let builds = DevBuilds::new(Arc::clone(&workspaces), workspace.clone());
    let said = builds.install(&dev_build(&device)).unwrap();
    assert!(said.contains(&dev), "{said}");

    let installed = tilo_rt::app()
        .block_on(workspaces.copies().app_versions(&workspace))
        .unwrap()
        .unwrap();
    let release = &installed
        .iter()
        .find(|installed| installed.release.app == dev)
        .expect("members find it among the workspace's apps")
        .release;
    assert!(release.dev, "marked as a development build");
    assert_eq!(
        release.publisher,
        hex::encode(device.public_key_bytes()),
        "published by the device that signed it"
    );
    // The person is told it is on their computer, in the record their shell shows notices from.
    let record = tilo_rt::app()
        .block_on(person_workspace::read_on::<Devices>(
            workspaces.copies(),
            &workspace,
            DEVICES,
        ))
        .expect("this test's app runtime")
        .expect("the record of their devices");
    assert!(
        record
            .notices
            .iter()
            .any(|(_, notice)| notice.title.contains("development build")),
        "the person is told it is installed: {:?}",
        record.notices
    );
    assert!(
        !keeps_records(&workspaces, placed, &dev),
        "an untrusted package is installed with no grant at all"
    );
    assert!(
        !keeps_records(&workspaces, placed, OF),
        "and the app it is a build of keeps none through it"
    );
    // The person's own consent, signed by them, to this build by its id and the key that signed
    // it: their yes, and nothing the installer did, is what gives it its records.
    consent(
        &workspaces,
        &workspace,
        tilo_action_policy::roles::dev_build_consent_grant(
            &workspace,
            &dev,
            &hex::encode(device.public_key_bytes()),
            &hex::encode(workspaces.device_cert().user_public_key),
        ),
    );
    assert!(
        keeps_records(&workspaces, placed, &dev),
        "their consent is what gives it its own records"
    );
    let elsewhere = tilo_rt::app()
        .block_on(workspaces.copies().app_versions(&other.to_string()))
        .unwrap()
        .unwrap();
    assert!(
        !elsewhere
            .iter()
            .any(|installed| installed.release.app == dev),
        "another workspace knows nothing of it: {elsewhere:?}"
    );
    assert!(!keeps_records(&workspaces, other, &dev));

    uninstall(&workspaces, &workspace, &dev);
    assert!(
        !keeps_records(&workspaces, placed, &dev),
        "uninstalling it takes its records back"
    );
}

/// A development build keeps nothing by a grant carried over from another build of its id: not
/// a consent to the build another key signed, nor the grant installing an app gives. Only the
/// person's consent to this exact build counts.
#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the workspaces and their service stay up until the test ends"
)]
fn a_grant_carried_over_from_another_key_gives_a_development_build_nothing() {
    let placed = WorkspaceId::new();
    let (workspaces, _directory, key, _cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_hosting_person(placed))
        .unwrap();
    // The build is signed by the device the workspace's service runs on, as a device signs its
    // own builds: only that device installs or changes a build's record.
    let device = SigningIdentity::from_signing_key(key);
    let dev = tilo_app_package::dev_app_id(OF, &device.public_key_bytes());
    let workspace = placed.to_string();
    DevBuilds::new(Arc::clone(&workspaces), workspace.clone())
        .install(&dev_build(&device))
        .unwrap();
    let person = hex::encode(workspaces.device_cert().user_public_key);
    let another = hex::encode(SigningIdentity::from_seed(&[0x43; 32]).public_key_bytes());
    consent(
        &workspaces,
        &workspace,
        tilo_action_policy::roles::dev_build_consent_grant(&workspace, &dev, &another, &person),
    );
    consent(
        &workspaces,
        &workspace,
        tilo_action_policy::roles::app_records_grant(&workspace, &dev, &person),
    );
    assert!(
        !keeps_records(&workspaces, placed, &dev),
        "a grant for the same id under another key, or the install's, gives the build nothing"
    );
    consent(
        &workspaces,
        &workspace,
        tilo_action_policy::roles::dev_build_consent_grant(
            &workspace,
            &dev,
            &hex::encode(device.public_key_bytes()),
            &person,
        ),
    );
    assert!(
        keeps_records(&workspaces, placed, &dev),
        "the person's consent to the build its key signed admits it"
    );
}

/// Uninstalling a development build takes back its person's consent with it, as a withdrawal the
/// workspace's history records: the same build installed again, by its id and its key, is not
/// admitted until its person consents again.
#[test]
#[allow(
    clippy::significant_drop_tightening,
    reason = "the workspaces and their service stay up until the test ends"
)]
fn uninstalling_a_development_build_takes_back_its_persons_consent() {
    let placed = WorkspaceId::new();
    let (workspaces, _directory, key, _cert, _lock) = tilo_rt::app()
        .block_on(ServiceWorkspaces::test_hosting_person(placed))
        .unwrap();
    // The build is signed by the device the workspace's service runs on, as a device signs its
    // own builds: only that device installs or changes a build's record.
    let device = SigningIdentity::from_signing_key(key);
    let dev = tilo_app_package::dev_app_id(OF, &device.public_key_bytes());
    let workspace = placed.to_string();
    let builds = DevBuilds::new(Arc::clone(&workspaces), workspace.clone());
    builds.install(&dev_build(&device)).unwrap();
    let consented = tilo_action_policy::roles::dev_build_consent_grant(
        &workspace,
        &dev,
        &hex::encode(device.public_key_bytes()),
        &hex::encode(workspaces.device_cert().user_public_key),
    );
    consent(&workspaces, &workspace, consented.clone());
    assert!(
        keeps_records(&workspaces, placed, &dev),
        "the person consents"
    );

    uninstall(&workspaces, &workspace, &dev);
    let log = tilo_rt::app()
        .block_on(workspaces.copies().membership_log(&workspace))
        .unwrap()
        .expect("the workspace's membership log");
    assert!(
        log.iter()
            .any(|line| line.contains("Revoke") && line.contains(consented.id.0.as_str())),
        "the workspace's history records the consent's withdrawal: {log:#?}"
    );

    builds.install(&dev_build(&device)).unwrap();
    assert!(
        !keeps_records(&workspaces, placed, &dev),
        "the same build installed again is not admitted until its person consents again"
    );
}

/// `grant`, written into `workspace` as the device's person signs it.
fn consent(workspaces: &ServiceWorkspaces, workspace: &str, grant: tilo_action_policy::Grant) {
    tilo_rt::app()
        .block_on(
            tilo_workspace_service::workspaces::fixtures::commit_member_change(
                workspaces.copies(),
                workspace,
                Change::Grant(grant),
            ),
        )
        .expect("this test's app runtime")
        .expect("the person gives the grant");
}

/// A person the workspace does not let install apps is told so, in words they act on, and the
/// build stays this device's alone.
#[test]
fn one_the_workspace_does_not_let_install_reads_why() {
    for refused in [
        ActionCallError::UnknownAction,
        ActionCallError::NotPermitted,
    ] {
        let said = refusal("org.example.notes.dev.42", &refused);
        assert!(
            said.contains("does not let you install apps") && said.contains("An owner"),
            "{said}"
        );
    }
}
