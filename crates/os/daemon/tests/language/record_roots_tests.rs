//! A built-in app's root, made on a device that writes its record with no window of the app
//! open: the language runtime the daemon links makes it, through the package the build carries,
//! and only on the device that keeps the workspace.

use std::sync::Arc;

use collab_types::store::{Cell, Resource, Value, wire::Command};
use ed25519_dalek::SigningKey;
use tilo_actions::MemberId;
use tilo_actions::remote::CatalogueQuery;
use tilo_resource_store::Stamp;
use tilo_user_identity::DeviceCapabilities;
use tilo_workspace_service::workspaces::fixtures::declare_app;
use tilolang_workspace::records::{built_in, member, with_tl_record};

/// Discussion: a built-in app a founding does not root, so a workspace founded here runs it with
/// no first record once it is installed, as an older workspace's apps have none.
const DISCUSSION: &str = "so.tilo.lang.discussion";

/// Discussion's first action, `comment`, which its record offers on its root: the app also offers a
/// `comment` of its own, so what only a root offers is the action on a resource named for one.
const FIRST_ACTION: &str = "comment";

/// Whether `workspaces`, a device's copy of `workspace`, offers Discussion's first action on its
/// root: what a record with a root offers and one without does not.
fn offered(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    person: &str,
) -> bool {
    let root = format!("tl:{DISCUSSION}:root-");
    workspaces
        .record_rows(
            workspace,
            &super::record_route(workspace, DISCUSSION),
            person,
        )
        .is_some_and(|rows| {
            rows.iter()
                .filter_map(|row| row.action.as_ref())
                .any(|action| {
                    action.address.action == FIRST_ACTION
                        && action.address.resource.starts_with(&root)
                })
        })
}

/// Tasks, the built-in app whose record this test roots.
const APP: &str = "so.tilo.tasks";
const KIND: &str = "tl.so.tilo.tasks.Task";

/// Tasks' root, made in a workspace that runs a version of the app — as every workspace that
/// installed the catalogue's apps runs one: a record this device writes names that version's
/// surface, so the write is merged instead of held for a version nobody names, and the root is
/// made once rather than attempted again every time a page is read.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_built_in_apps_root_is_made_where_the_workspace_runs_the_app() {
    let device = super::Device::start("Tasks", None).await;
    let cert = &device.cert;
    let workspaces = device.workspaces();
    let workspace = device.workspace.clone();
    let server = device.host();
    let surface = built_in(APP)
        .unwrap()
        .expect("Tasks is built into this build")
        .surface(APP)
        .expect("Tasks declares its surface");
    // Tasks' types are declared so this device's write of a task is judged by them.
    declare_app(server, APP, &surface);
    collab_types::surface::SurfaceFile::compiled(&surface).expect("the built-in surface reads");
    // The version the workspace runs names its surface by its hash, as an installed release
    // does: one install through the workspace's published `install-app`.
    super::govern(
        workspaces,
        &workspace,
        cert,
        "install-app",
        serde_json::json!({
            "app": APP,
            "version": "1.0.0",
            "surface": blake3::hash(&surface).to_hex().to_string(),
            "package": "00".repeat(32),
            "publisher": "00".repeat(32),
            "dev": true,
        }),
    )
    .await
    .expect("the workspace runs a version of Tasks");
    // The record's channel keys are here before it is written.
    let route = super::record_route(&workspace, APP);
    assert!(
        workspaces
            .own_route_keys(&route, true)
            .await
            .expect("the workspace answers for its keys")
            .is_ok(),
        "the record's channel keys are here"
    );
    // One task through this device's own store, so the record holds something to root.
    let person = hex::encode(cert.user_public_key);
    workspaces
        .own_resource_command(
            &tilo_app_host::services::DeviceSelf::for_tests(),
            &workspace,
            APP,
            Command::Put {
                kind: KIND.into(),
                id: "t-0".into(),
                resource: Resource {
                    readers: "*".into(),
                    parent: None,
                    order: None,
                    fields: [("title".to_owned(), Cell::One(Value::Text("Task 0".into())))].into(),
                    read: None,
                },
                stamp: Stamp {
                    verb: "$create".into(),
                    invoker: Stamp::by(&tilo_member_types::Actor::Member(MemberId::person(
                        person.clone(),
                    ))),
                    invocation: "t-0".into(),
                    ..Stamp::default()
                },
            },
            Vec::new(),
        )
        .await
        .expect("this device writes the task");
    let packages = built_in(APP)
        .unwrap()
        .expect("Tasks is built into this build");
    let viewer = member(MemberId::person(person.clone()));
    let root = with_tl_record(
        workspaces,
        &workspace,
        &packages,
        (viewer, &person),
        |opened| {
            opened
                .host()
                .root_of(APP)
                .map(|root| root.id_string())
                .map_err(|error| error.to_string())
        },
    )
    .await
    .expect("the root is made");
    // The root the launcher shows a window on: read back through the record as a page reads it.
    assert!(
        root.starts_with("root-"),
        "the record names a root resource: {root}"
    );
    assert!(
        workspaces
            .record_page(&workspace, &route, &person, &CatalogueQuery::default())
            .is_some(),
        "the record reads back once its root is made"
    );
    device.shutdown().await;
}

/// A device that holds a workspace as one that serves it makes none of its apps' roots as it
/// reads the app list, though its copy runs the app: a record starts at an install or a
/// bring-over, never at a read, and two devices making one root before they sync would add what
/// the app's first setup adds twice. The device that keeps the workspace makes it at an install,
/// and the app's action on its whole is offered there.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_does_not_keep_a_workspace_makes_none_of_its_apps_roots() {
    use tilo_workspace_service::workspaces::PreAdmitRequest;
    use tilo_workspace_service::workspaces::fixtures::{
        TestGroupKeys, device_cert, hosting_device_with, install_app, install_app_rooted,
        invitation_text, signed_pre_admission, test_host_holding_mounting,
        test_host_holding_mounting_as_member, uninstall_app,
    };

    // The workspace is founded with no app this device's cache holds, and none a registry
    // offers: the two apps come in below, as a workspace that ran no default app has them.
    let apps = tempfile::tempdir().unwrap();
    let config = tempfile::tempdir().unwrap();
    let mut env = tilo_test_env::ScopedEnv::new();
    env.remove("TILO_APPS_SYSTEM_DIR")
        .set("TILO_APPS_DATA_DIR", apps.path())
        .set("TILO_STORE_CONFIG_DIR", config.path())
        .set("TILO_WORKSPACE_REGISTRIES", r#"{"registries": []}"#);
    let owner_dir = tempfile::tempdir().unwrap();
    let member_dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (owner_key, owner_cert) = hosting_device_with(DeviceCapabilities::member());
    let owner = test_host_holding_mounting(
        owner_dir.path(),
        &owner_key,
        &owner_cert,
        Arc::clone(&keys),
        tilolang_workspace::host(),
    )
    .await;
    let workspace = owner
        .workspaces()
        .create("Discussion")
        .await
        .unwrap()
        .workspace;
    let person = hex::encode(owner_cert.user_public_key);
    // Written as an older build's install wrote it: the app's record, with no root.
    install_app(owner.workspaces(), &workspace, DISCUSSION)
        .await
        .expect("the workspace runs the app");
    assert!(
        !offered(owner.workspaces(), &workspace, &person),
        "{DISCUSSION} offers no action on its whole without a root"
    );
    // A second device of the person's joins: it takes part in the workspace without keeping it.
    let (member_key, member_cert) = device_cert(
        &SigningKey::from_bytes(&[41; 32]),
        "member",
        DeviceCapabilities::member(),
    );
    let invite = owner
        .workspaces()
        .pre_admit(
            &owner_cert,
            PreAdmitRequest {
                request_id: [41; 32],
                grant: signed_pre_admission(&workspace, b"record-reader"),
                recipient_user_public_key: Some(member_cert.user_public_key),
                inviter_name: None,
            },
        )
        .await
        .unwrap();
    let member = test_host_holding_mounting_as_member(
        member_dir.path(),
        &member_key,
        &member_cert,
        keys,
        tilolang_workspace::host(),
    )
    .await;
    member
        .workspaces()
        .join_member(&invitation_text(&invite.signed_invitation))
        .await
        .expect("the second device joins the workspace");
    // Its copy runs the app, so what keeps it from making a root is that it does not keep the
    // workspace, not that it cannot read the app.
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let runs = member
            .workspaces()
            .app_versions(&workspace)
            .await
            .is_ok_and(|versions| {
                versions
                    .iter()
                    .any(|installed| installed.release.app == DISCUSSION)
            });
        if runs {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the joining device never read that it runs {DISCUSSION}"
        );
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    // Reading the app list on the device that does not keep the workspace makes nothing.
    assert!(
        !offered(member.workspaces(), &workspace, &person),
        "a device that does not keep the workspace made {DISCUSSION}'s root"
    );
    // Neither does reading it on the device that keeps the workspace: a record starts at an
    // install or a bring-over, and a read repairs none.
    let read = owner.workspaces().app_versions(&workspace).await;
    assert!(
        read.is_ok(),
        "the device that keeps the workspace reads what it runs"
    );
    assert!(
        !offered(owner.workspaces(), &workspace, &person),
        "reading the app list made {DISCUSSION}'s root"
    );
    // The install makes it, as every install does, and the app's action on its whole is offered.
    uninstall_app(owner.workspaces(), &workspace, DISCUSSION)
        .await
        .expect("the workspace takes the app's uninstall");
    install_app_rooted(owner.workspaces(), &workspace, DISCUSSION)
        .await
        .expect("the workspace installs the app");
    assert!(
        offered(owner.workspaces(), &workspace, &person),
        "the install made {DISCUSSION}'s root"
    );
    member.shutdown().await;
    owner.shutdown().await;
}

/// How many resources `app`'s record of `workspace` holds under its root: what a root made once
/// counts, and a root made twice over counts twice.
fn roots(
    workspaces: &tilo_workspace_service::workspaces::Workspaces,
    workspace: &str,
    person: &str,
    app: &str,
) -> usize {
    let root = format!("tl:{app}:root-");
    workspaces
        .record_rows(workspace, &super::record_route(workspace, app), person)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| row.action.as_ref())
                .filter(|action| action.address.resource.starts_with(&root))
                .count()
        })
        .unwrap_or_default()
}

/// A workspace an older build made names a version of an app in its governance and holds none in
/// its store: the bring-over a start runs writes the records, and a bring-over is an install, so
/// the app's root is made there, with no window of it open. A second bring-over of the same
/// workspace writes nothing it already holds, and makes no second root.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_bring_over_roots_the_apps_it_brings_in_once() {
    use tilo_workspace_service::workspaces::MemberDevice;
    use tilo_workspace_service::workspaces::fixtures::{
        TestGroupKeys, bring_over_a_workspace_an_older_build_made, bring_over_as_a_start_does,
        declare_built_in_app, dev_release, hosting_device_with, test_host_holding_mounting,
    };

    let dir = tempfile::tempdir().unwrap();
    let keys = Arc::new(TestGroupKeys::default());
    let (key, cert) = hosting_device_with(DeviceCapabilities::member());
    let person = hex::encode(cert.user_public_key);
    let host =
        test_host_holding_mounting(dir.path(), &key, &cert, keys, tilolang_workspace::host()).await;
    let workspaces = host.workspaces().clone();
    workspaces.set_member_device(Arc::new(MemberDevice {
        cert: cert.clone(),
        signer: Arc::new(key.clone()),
    }));
    // The app's surface is declared here before its root is written, as a daemon declares the
    // apps it carries, and its version is the one the older copy's map names.
    declare_built_in_app(&host, APP);
    let installed = tilo_peer_state::InstalledApp {
        release: dev_release(APP).expect("this build carries a release of the app"),
        installed_by: person.clone(),
        installed_at_ns: 1,
    };
    let workspace =
        bring_over_a_workspace_an_older_build_made(&workspaces, "Brought over", &installed, &key)
            .await
            .expect("the bring-over runs");
    let once = roots(&workspaces, &workspace, &person, APP);
    assert!(
        once > 0,
        "the bring-over made no root of {APP}, which it brought in"
    );
    // The second bring-over finds what the first wrote and makes nothing again.
    bring_over_as_a_start_does(&workspaces, &workspace, &installed, &key)
        .await
        .expect("the second bring-over runs");
    assert_eq!(
        roots(&workspaces, &workspace, &person, APP),
        once,
        "a second bring-over made the root again"
    );
    host.shutdown().await;
}
