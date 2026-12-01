//! An app version's types are declared before its root is written: installing an app, or moving
//! it to a version that declares a type the one before did not, leaves the store judging that
//! version's kinds, or the root write is refused as undeclared.

use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};
use tilo_actions::remote::ReceiptStatus;
use tilo_resource_store::Stamp;

use super::super::fixtures;

/// A host serving its own member copies, as a device does, the workspace it made, and the
/// service: what makes the app's root, and its record, this device's own write.
async fn hosting(name: &str) -> (tempfile::TempDir, fixtures::TestHost, String) {
    let dir = tempfile::tempdir().expect("a state directory");
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces.set_member_device(std::sync::Arc::new(super::super::MemberDevice {
        cert: cert.clone(),
        signer: std::sync::Arc::new(key.clone()),
    }));
    let workspace = workspaces
        .create(name)
        .await
        .expect("this host makes a workspace")
        .workspace;
    (dir, server, workspace)
}

/// A compiled surface declaring one record per kind, each with a `title` and the app's own
/// `type` verb.
fn surface(kinds: &[&str]) -> Vec<u8> {
    use std::fmt::Write as _;
    let mut toml = String::new();
    for kind in kinds {
        write!(
            toml,
            "[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\nversion = 1\nfields = [{{ path = \"title\", type = \"text\" }}]\n\n[[resources.verbs]]\nid = \"type\"\nkind = \"undoable\"\n\n"
        )
        .expect("a String takes text");
    }
    tilo_surface_compile::compile(&toml)
        .expect("a surface")
        .into_bytes()
}

/// What a person reads of a write the store refused as one no declared verb or type allows.
fn undeclared() -> String {
    crate::i18n::message(
        None,
        "store-refused-undeclared",
        &tilo_history::FluentArgs::new(),
    )
}

/// Install `app` at the version whose surface is `surface` (`None` for a version that names
/// none) through the workspace's published `install-app`, as opening an app the device holds
/// asks for it.
async fn install(
    workspaces: &super::super::Workspaces,
    workspace: &str,
    app: &str,
    surface: Option<&[u8]>,
    version: &str,
) {
    let mut release = serde_json::json!({
        "app": app,
        "version": version,
        "package": "00".repeat(32),
        "publisher": "00".repeat(32),
        "dev": true,
    });
    if let Some(surface) = surface {
        release["surface"] = blake3::hash(surface).to_hex().to_string().into();
    }
    let request = fixtures::request(workspace, "install-app", release);
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(workspace);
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
}

/// Make `app`'s root of `kind` in `workspace`, as the app's runtime makes it when the app is
/// installed or its record is first read.
async fn make_root(
    workspaces: &super::super::Workspaces,
    workspace: &str,
    app: &str,
    kind: &str,
) -> Result<(), String> {
    write_root(workspaces, workspace, app, kind, ("type", "root")).await
}

/// [`make_root`], stamped with the verb `verb` and titled `title`.
async fn write_root(
    workspaces: &super::super::Workspaces,
    workspace: &str,
    app: &str,
    kind: &str,
    (verb, title): (&str, &str),
) -> Result<(), String> {
    write_root_as(
        workspaces,
        workspace,
        app,
        kind,
        (verb, title),
        &format!("root-{kind}"),
    )
    .await
}

/// [`write_root`] as the invocation `invocation`.
async fn write_root_as(
    workspaces: &super::super::Workspaces,
    workspace: &str,
    app: &str,
    kind: &str,
    (verb, title): (&str, &str),
    invocation: &str,
) -> Result<(), String> {
    workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            workspace,
            app,
            Command::Put {
                kind: kind.to_owned(),
                id: format!("root-{kind}"),
                resource: Resource {
                    readers: "*".to_owned(),
                    parent: None,
                    order: None,
                    fields: [("title".to_owned(), Cell::One(Value::Text(title.into())))].into(),
                    read: None,
                },
                stamp: Stamp {
                    verb: verb.to_owned(),
                    invoker: hex::encode(workspaces.device_cert().user_public_key),
                    invocation: invocation.to_owned(),
                    ..Stamp::default()
                },
            },
            Vec::new(),
        )
        .await
        .map(drop)
}

/// A fresh workspace that installs an app declares the version's types before the app's root is
/// written: the write is judged, not refused as a kind nothing declares. The version is one
/// this device has no package of, only its compiled declaration kept as content: a package the
/// device names declares its kinds in every workspace, whether it runs the app or not.
#[tokio::test(flavor = "multi_thread")]
async fn an_installs_version_is_declared_before_its_root_is_written() {
    const APP: &str = "test.root.install";
    const ROOT: &str = "tl.test.root.App";
    let (_state, server, workspace) = hosting("Roots").await;
    let workspaces = server.workspaces();
    let surface = surface(&[ROOT]);
    assert!(
        crate::surfaces::keep(&blake3::hash(&surface).to_hex(), &surface),
        "the version's declaration is kept as content"
    );
    let refused = make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect_err("a workspace that runs no version of the app declares none of its kinds");
    assert_eq!(
        refused,
        undeclared(),
        "the root is refused by no declared type, in the person's words"
    );
    install(workspaces, &workspace, APP, Some(&surface), "1.0.0").await;
    make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect("the installed version's root is written");
    server.shutdown().await;
}

/// A root the workspace holds already is not made again: a device whose runtime read the root as
/// missing just before it landed asks to make it a second time, and that making writes nothing,
/// so no second first change of the root stands beside the one every later change builds on.
#[tokio::test(flavor = "multi_thread")]
async fn a_root_made_again_writes_nothing() {
    const APP: &str = "test.root.again";
    const ROOT: &str = "tl.test.again.App";
    let (_state, server, workspace) = hosting("Again").await;
    let workspaces = server.workspaces();
    let surface = tilo_surface_compile::compile(&format!(
        "[[resources]]\nkind = \"{ROOT}\"\nlabel = \"{ROOT}\"\nversion = 1\nfields = [{{ path = \"title\", type = \"text\" }}]\n\n[[resources.verbs]]\nid = \"{}\"\nkind = \"undoable\"\n",
        tilo_actions::CREATE_ACTION
    ))
    .expect("a surface")
    .into_bytes();
    workspaces.declare_package_surface(APP, &surface);
    install(workspaces, &workspace, APP, Some(&surface), "1.0.0").await;
    let create = tilo_actions::CREATE_ACTION;
    write_root_as(
        workspaces,
        &workspace,
        APP,
        ROOT,
        (create, "first"),
        "first",
    )
    .await
    .expect("the root is made");
    write_root_as(
        workspaces,
        &workspace,
        APP,
        ROOT,
        (create, "second"),
        "second",
    )
    .await
    .expect("making it again is answered, as made");
    let versions = workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            Command::Versions {
                kind: ROOT.to_owned(),
                id: format!("root-{ROOT}"),
            },
            Vec::new(),
        )
        .await
        .expect("the root's versions are read");
    let collab_types::store::wire::Reply::Versions(versions) = versions else {
        panic!("the root's versions: {versions:?}");
    };
    assert_eq!(versions.len(), 1, "the root was made once: {versions:?}");
    server.shutdown().await;
}

/// A write stamped with a verb the installed version never declared is refused, and what the
/// person reads of it says what happened and what to do, never the store's own account.
#[tokio::test(flavor = "multi_thread")]
async fn a_write_of_an_undeclared_verb_is_refused_in_words() {
    const APP: &str = "test.root.verb";
    const ROOT: &str = "tl.test.verb.App";
    let (_state, server, workspace) = hosting("Verbs").await;
    let workspaces = server.workspaces();
    let surface = surface(&[ROOT]);
    workspaces.declare_package_surface(APP, &surface);
    install(workspaces, &workspace, APP, Some(&surface), "1.0.0").await;
    let refused = write_root(workspaces, &workspace, APP, ROOT, ("cgdzmrum", "root"))
        .await
        .expect_err("no version of the app declares the verb");
    assert_eq!(refused, undeclared(), "the refusal is said in words");
    assert!(
        !refused.contains("cgdzmrum") && !refused.contains("Undeclared"),
        "no plumbing reaches the person: {refused}"
    );
    server.shutdown().await;
}

/// Moving the workspace to a version that declares a type the one before did not declares it
/// before the new version's root is written.
#[tokio::test(flavor = "multi_thread")]
async fn an_upgrades_version_is_declared_before_its_new_root_is_written() {
    const APP: &str = "test.root.upgrade";
    const OLD: &str = "tl.test.root.Old";
    const NEW: &str = "tl.test.root.New";
    let (_state, server, workspace) = hosting("Upgrades").await;
    let workspaces = server.workspaces();
    let first = surface(&[OLD]);
    workspaces.declare_package_surface(APP, &first);
    install(workspaces, &workspace, APP, Some(&first), "1.0.0").await;
    make_root(workspaces, &workspace, APP, OLD)
        .await
        .expect("the first version's root is written");
    let second = surface(&[NEW]);
    workspaces.declare_package_surface(APP, &second);
    install(workspaces, &workspace, APP, Some(&second), "2.0.0").await;
    make_root(workspaces, &workspace, APP, NEW)
        .await
        .expect("the new version's root is written");
    server.shutdown().await;
}

/// A version installed while its surface is nowhere here declares nothing yet, and the store
/// looks again once its surface is here — so a surface that arrives between two writes, with
/// nothing telling this process it did (a surface another start kept in the content store),
/// declares the version before its root is written.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_whose_surface_arrives_later_declares_before_its_root_is_written() {
    const APP: &str = "test.root.late";
    const ROOT: &str = "tl.test.late.App";
    if !tilo_test_env::in_own_process_here(
        module_path!(),
        "a_version_whose_surface_arrives_later_declares_before_its_root_is_written",
    ) {
        return;
    }
    let (state, server, workspace) = hosting("Late surface").await;
    let workspaces = server.workspaces();
    let surface = surface(&[ROOT]);
    let hash = blake3::hash(&surface).to_hex().to_string();
    // The workspace runs a version whose surface this device does not hold.
    install(workspaces, &workspace, APP, Some(&surface), "1.0.0").await;
    let refused = make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect_err("the version's surface is nowhere here, so its kind is not declared");
    assert_eq!(
        refused,
        undeclared(),
        "the root is refused by no declared type, in the person's words"
    );
    // The surface arrives as the content store of a start that kept it: no count moves here.
    let surfaces = state.path().join("surfaces");
    std::fs::create_dir_all(&surfaces).expect("the content store");
    std::fs::write(surfaces.join(&hash), &surface).expect("the surface is kept");
    make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect("the store looks again and writes the version's root");
    server.shutdown().await;
}

/// A version the workspace runs whose record names no surface is judged by the surface this
/// device runs the app with, as a reader of its records reads it: its root is written.
#[tokio::test(flavor = "multi_thread")]
async fn a_version_that_names_no_surface_declares_what_the_device_runs() {
    const APP: &str = "test.root.nosurface";
    const ROOT: &str = "tl.test.nosurface.App";
    let (_state, server, workspace) = hosting("No surface").await;
    let workspaces = server.workspaces();
    let surface = surface(&[ROOT]);
    workspaces.declare_package_surface(APP, &surface);
    install(workspaces, &workspace, APP, None, "1.0.0").await;
    make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect("the surface this device runs the app with judges its record");
    server.shutdown().await;
}

/// A reader holding on an app's record is woken when the record's fields are written, though
/// the store keeps it in a document with the other records of its kind: a native part follows
/// its package's record by its id, never by the document the store placed it in.
#[tokio::test(flavor = "multi_thread")]
async fn a_watched_record_the_store_keeps_wakes_its_reader_when_it_is_written() {
    use tilo_actions::remote::ResourceReads as _;
    const APP: &str = "test.root.watched";
    const ROOT: &str = "tl.test.watched.App";
    let (_state, server, workspace) = hosting("Watched").await;
    let workspaces = server.workspaces();
    let surface = surface(&[ROOT]);
    workspaces.declare_package_surface(APP, &surface);
    install(workspaces, &workspace, APP, Some(&surface), "1.0.0").await;
    make_root(workspaces, &workspace, APP, ROOT)
        .await
        .expect("the root is written");
    let reads = workspaces.resource_reads();
    let caller = fixtures::caller(workspaces.device_cert()).in_workspace(&workspace);
    let address = tilo_actions::remote::ResourceAddress {
        workspace: workspace.clone(),
        app: APP.to_owned(),
        record: format!("root-{ROOT}"),
    };
    let (wake, woken) = tilo_actions::remote::ResourceWake::new();
    reads
        .watch(&caller, &address, &wake)
        .await
        .expect("the device's person watches the record");
    assert!(wake.waiting(), "nothing woke it before the write");
    write_root(workspaces, &workspace, APP, ROOT, ("type", "renamed"))
        .await
        .expect("the root is written again");
    tilo_test_env::within("the write wakes the reader", woken).await;
    server.shutdown().await;
}
