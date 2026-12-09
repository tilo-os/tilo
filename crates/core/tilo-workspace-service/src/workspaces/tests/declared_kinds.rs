//! Every kind a write path names is declared in the store a normal start builds.
//!
//! A workspace's store refuses a change that writes a record kind no declared surface names
//! ([`tilo_resource_store::admit::Refusal::Undeclared`]). A kind the system writes is therefore
//! declared from its type where the service starts, so every device that judges the record knows
//! it, whether or not the app that keeps it is installed there. This walks the kinds the
//! system's own write paths name, and the kinds every app of the workspace ships, against the
//! store a start builds: a write whose kind is not declared fails here, where the test says
//! which, rather than in a person's session. Then it makes the platform's own writes — a queued
//! outside effect handed over, and each verb no app declares — on a record that store declares.
//!
//! A new system write names its kind here by the same constant its write site names.

use std::collections::{BTreeMap, BTreeSet};

use collab_types::app_surface::Surfaces;
use collab_types::store::wire::Command;
use collab_types::store::{Cell, Resource, Value};
use tilo_actions::surface::FieldType;
use tilo_resource_store::{Schema, Stamp, Store, reference, wire};

/// The kind of the record an app's action queues when it reaches outside the workspace, which
/// every app's surface declares.
const EFFECT: &str = "tilolang.effect";

/// A record kind and the app that keeps it, as its write site names them.
struct Record {
    app: String,
    kind: String,
}

/// `app`'s record of `kind`.
fn record(app: impl Into<String>, kind: impl Into<String>) -> Record {
    Record {
        app: app.into(),
        kind: kind.into(),
    }
}

/// The record kinds the system keeps, as one declaration (`system_records`): the person's own
/// records, what a workspace's owner alone keeps of it and the workspace records kept for apps.
fn system_records() -> Vec<Record> {
    crate::workspaces::system_records::records()
        .iter()
        .map(|kept| record(kept.app, (kept.kind)().kind()))
        .collect()
}

#[test]
fn every_kind_a_write_path_names_is_declared_in_the_store_a_start_builds() {
    let surfaces = Surfaces::default();
    crate::service::ServiceSessions::declare_start_surfaces(&surfaces)
        .expect("the surfaces a start declares write as the files their records are judged by");
    // What every app of a workspace ships, as a server that runs its programs names it.
    for (app, _, surface) in fleet_catalogue::surfaced() {
        surfaces.register_package(app, surface.as_bytes());
    }
    // The store `Workspaces::store_with_surfaces` builds: the reference kind, then every
    // resource of every surface the start named.
    let mut store = Store::new("workspace");
    store
        .declare(reference::schema())
        .expect("the reference type is declared");
    for (app, surface) in surfaces.resources() {
        store.declare(Schema::of_app(&app, &surface)).unwrap();
    }

    platform_writes_land(&mut store, &surfaces);

    let mut named = system_records();
    // Every kind an app's shipped surface declares: registered as the app ships it, no kind is
    // left out of the store that judges its records.
    for (app, _, surface) in fleet_catalogue::surfaced() {
        let file = collab_types::surface::SurfaceFile::compiled(surface.as_bytes())
            .unwrap_or_else(|error| panic!("{app}'s surface does not read: {error}"));
        for resource in file.resources {
            named.push(record(app, resource.kind));
        }
    }
    let mut missing: BTreeSet<(String, String)> = BTreeSet::new();
    for Record { app, kind } in named {
        if store.schema().get(&kind).is_none() {
            missing.insert((app, kind));
        }
    }
    assert!(
        missing.is_empty(),
        "the store a start builds declares no type for:\n{}\n\nA kind the system writes is \
         declared from its type where the service starts (`person_workspace::declare_kinds` \
         through `Surfaces::declare_system` for a workspace record, `keep_surface` for an app's \
         own), and listed in `collab_types::WORKSPACE_DOCUMENTS` when the system keeps it for \
         every workspace.",
        missing
            .iter()
            .map(|(app, kind)| format!("  {app}: {kind}"))
            .collect::<Vec<_>>()
            .join("\n")
    );
}

/// A setting is written in a workspace that runs no app, as every start declares the settings.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_setting_is_written_in_a_workspace_that_runs_no_app() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let signer = std::sync::Arc::new(key);
    let device = crate::workspaces::MemberDevice { cert, signer };
    workspaces.set_member_device(std::sync::Arc::new(device));
    let workspace = workspaces.create("Settings").await.unwrap().workspace;
    let (mut resource, mut stamp) = (Resource::default(), Stamp::default());
    resource.readers = "*".to_owned();
    stamp.verb = settings_store::workspace::verb("mode");
    let (kind, id) = ("settings.appearance".to_owned(), "appearance".to_owned());
    let put = Command::Put {
        kind,
        id,
        resource,
        stamp,
    };
    let app = settings_store::workspace::SURFACE_APP;
    let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(
        ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
    );
    let written = workspaces.own_resource_command(&itself, &workspace, app, put, Vec::new());
    written.await.unwrap();
}

/// A record kind of an app the workspace runs is written after a restart, before the app runs
/// anywhere: the workspace's governance names the version it runs, and the package this device
/// holds declares it, so a person's edit that arrives by sync after a reboot is admitted, and a
/// record kind never waits for the app to run again.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_declared_kind_is_written_after_a_restart_before_any_app_runs() {
    const APP: &str = "test.after-restart";
    const KIND: &str = "test.after-restart.Kept";
    let declared = tilo_surface_compile::compile(
        "[[resources]]\nkind = \"test.after-restart.Kept\"\nlabel = \"Kept\"\nversion = 1\nfields = [{ path = \"title\", type = \"text\" }]\n\n[[resources.verbs]]\nid = \"keep\"\nkind = \"undoable\"\nlabel = \"Keep\"\n",
    )
    .expect("a package's declaration");
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let member = || {
        std::sync::Arc::new(crate::workspaces::MemberDevice {
            cert: cert.clone(),
            signer: std::sync::Arc::new(key.clone()),
        })
    };
    let workspaces = server.workspaces();
    workspaces.set_member_device(member());
    workspaces.declare_package_surface(APP, declared.as_bytes());
    let workspace = workspaces.create("Restarted").await.unwrap().workspace;
    // The workspace runs the app, as opening it installs it there.
    let release = serde_json::json!({
        "app": APP,
        "version": "1.0.0",
        "package": "00".repeat(32),
        "publisher": "00".repeat(32),
        "surface": blake3::hash(declared.as_bytes()).to_hex().to_string(),
    });
    let receipt = workspaces
        .providers()
        .invoke(
            &crate::workspaces::fixtures::caller(workspaces.device_cert()).in_workspace(&workspace),
            crate::workspaces::fixtures::request(&workspace, "install-app", release),
        )
        .expect("the device answers its workspace's install")
        .await
        .expect("the install answers")
        .expect("the workspace takes the install");
    assert!(
        matches!(
            receipt.status,
            tilo_actions::remote::ReceiptStatus::Completed { .. }
        ),
        "the install completes: {:?}",
        receipt.status
    );
    server.shutdown().await;

    // A start names every package this device holds, as the daemon's does from its package
    // store; no app of the workspace is run.
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces.set_member_device(member());
    workspaces.declare_package_surface(APP, declared.as_bytes());
    let put = Command::Put {
        kind: KIND.to_owned(),
        id: "kept-1".to_owned(),
        resource: Resource {
            readers: "*".to_owned(),
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text("kept".into())))]),
            ..Resource::default()
        },
        stamp: Stamp {
            verb: "keep".to_owned(),
            invoker: "ada".to_owned(),
            invocation: "i1".to_owned(),
            ..Stamp::default()
        },
    };
    workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            put,
            Vec::new(),
        )
        .await
        .unwrap_or_else(|error| panic!("the declared kind is written after a restart: {error}"));
    server.shutdown().await;
}

/// The system's own kinds are declared in a workspace that installed no app, as it starts and
/// again after a restart: the records the system keeps, and the workspace's shared desktop, each
/// person's view of it and each window's view, which every device writes whatever apps run.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_systems_kinds_are_declared_in_a_workspace_that_installed_no_app() {
    let mut kinds: Vec<Record> = system_records();
    for desktop in [
        tilo_desktop_model::record::layout(),
        tilo_desktop_model::record::person_view(),
        tilo_desktop_model::record::window_view(),
    ] {
        kinds.push(record(
            tilo_desktop_model::ownership::DESKTOP_APP,
            desktop.kind,
        ));
    }
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspace = server.workspaces().create("Bare").await.unwrap().workspace;
    let undeclared = async |workspaces: &crate::workspaces::Workspaces| {
        let state = workspaces.workspace(&workspace).await.unwrap();
        let mut hosted = state.lock().await;
        let store = workspaces.store_of(&mut hosted);
        kinds
            .iter()
            .filter(|kept| store.schema().get(&kept.kind).is_none())
            .map(|kept| format!("{} of {}", kept.kind, kept.app))
            .collect::<Vec<_>>()
    };
    let missing = undeclared(server.workspaces()).await;
    assert!(
        missing.is_empty(),
        "undeclared as the workspace starts: {missing:?}"
    );
    server.shutdown().await;
    let server = super::test_host(dir.path(), &key, &cert).await;
    let missing = undeclared(server.workspaces()).await;
    assert!(
        missing.is_empty(),
        "undeclared after a restart: {missing:?}"
    );
    server.shutdown().await;
}

/// Every settings section is written in a workspace that runs no app: the person's and the
/// device's alike, the hint record the shell teaches from and the search history it keeps.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn every_settings_section_is_written_in_a_workspace_that_runs_no_app() {
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    let signer = std::sync::Arc::new(key);
    let device = crate::workspaces::MemberDevice { cert, signer };
    let device_key = hex::encode(device.cert.device_public_key);
    workspaces.set_member_device(std::sync::Arc::new(device));
    let workspace = workspaces.create("Settings").await.unwrap().workspace;
    let app = settings_store::workspace::SURFACE_APP;
    let resource = Resource {
        readers: "*".to_owned(),
        ..Resource::default()
    };
    // The write a setting makes: the record founded, then its field set by the field's own
    // setter, one batch as the session's pass carries it.
    for (kind, id, field) in [
        (
            "settings.control-hints".to_owned(),
            "settings/control-hints".to_owned(),
            "learned",
        ),
        (
            "settings.search-history".to_owned(),
            format!("devices/{device_key}/settings/search-history"),
            "chosen",
        ),
    ] {
        let stamp = Stamp {
            verb: settings_store::workspace::verb(field),
            ..Stamp::default()
        };
        let put = Command::Put {
            kind: kind.clone(),
            id: id.clone(),
            resource: resource.clone(),
            stamp: stamp.clone(),
        };
        let edit = Command::Edit {
            kind: kind.clone(),
            id,
            edits: vec![collab_types::store::wire::Edit::Set {
                field: field.to_owned(),
                value: serde_json::json!("kept"),
            }],
            stamp,
        };
        let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(
            ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
        );
        let written = workspaces.own_resource_command(
            &itself,
            &workspace,
            app,
            Command::Batch(vec![put, edit]),
            Vec::new(),
        );
        written
            .await
            .unwrap_or_else(|error| panic!("{kind}: {error}"));
    }
}

/// A command an app asks under a verb the platform writes under is refused: the wider write set
/// is the platform's alone. The same record under the app's own verb is written, so the refusal
/// is the verb's, not the record's.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn an_apps_command_under_the_platforms_verb_is_refused() {
    const APP: &str = "test.platform-command";
    const KIND: &str = "test.platform-command.kind";
    let declared = tilo_surface_compile::compile(
        "[[resources]]\nkind = \"test.platform-command.kind\"\nlabel = \"Own\"\nversion = 1\nfields = [{ path = \"title\", type = \"text\" }]\n\n[[resources.verbs]]\nid = \"type\"\nkind = \"undoable\"\n",
    )
    .expect("a package's declaration");
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces.set_member_device(std::sync::Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: std::sync::Arc::new(key.clone()),
    }));
    workspaces.declare_package_surface(APP, declared.as_bytes());
    let workspace = workspaces.create("Platform").await.unwrap().workspace;
    crate::workspaces::fixtures::install_app(workspaces, &workspace, APP)
        .await
        .unwrap();
    let put = |verb: &str| Command::Put {
        kind: KIND.to_owned(),
        id: format!("{verb}-record"),
        resource: Resource {
            readers: "*".to_owned(),
            parent: None,
            order: None,
            fields: BTreeMap::from([("title".to_owned(), Cell::One(Value::Text("t".into())))]),
            read: None,
        },
        stamp: Stamp {
            verb: verb.to_owned(),
            invoker: "ada".to_owned(),
            invocation: format!("{verb}-invocation"),
            ..Stamp::default()
        },
    };
    for verb in tilo_resource_store::PLATFORM_VERBS {
        let refused = workspaces
            .own_resource_command(
                &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                    ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
                ),
                &workspace,
                APP,
                put(verb),
                Vec::new(),
            )
            .await
            .expect_err("no app writes under a reserved verb");
        assert!(refused.contains("platform's own verb"), "{verb}: {refused}");
    }
    workspaces
        .own_resource_command(
            &tilo_broker_core::services::DeviceSelf::of_the_device_key(
                ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
            ),
            &workspace,
            APP,
            put("type"),
            Vec::new(),
        )
        .await
        .expect("the app's own verb writes its record");
    server.shutdown().await;
}

/// One service keeps two workspaces that run different versions of one app, and a third that
/// runs none of it: each judges the app's writes by the version it runs, and only by that one.
#[cfg(feature = "apps")]
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
#[expect(
    clippy::too_many_lines,
    reason = "two versions of one app, three workspaces and the write each judges"
)]
async fn each_workspace_judges_an_apps_writes_by_the_version_it_runs() {
    const APP: &str = "test.pin";
    // The record a queued effect waits in, which no verb of the app writes, and the app's mail,
    // whose `send` queues `smtp.send` in the new version alone; the old version has a type more.
    let effect = "[[resources]]\nkind = \"tilolang.effect\"\nlabel = \"Effect\"\nversion = 1\nfields = [{ path = \"app\", type = \"text\" }, { path = \"capability\", type = \"text\" }]\n\n";
    let kind = |kind: &str, verb: &str| {
        format!(
            "[[resources]]\nkind = \"{kind}\"\nlabel = \"{kind}\"\nversion = 1\nfields = [{{ path = \"title\", type = \"text\" }}]\n\n[[resources.verbs]]\nid = \"send\"\nkind = \"undoable\"\n{verb}\n"
        )
    };
    let new = format!(
        "{effect}{}",
        kind("tl.test.pin.Mail", "outside = [\"smtp.send\"]")
    );
    let old = format!(
        "{effect}{}{}",
        kind("tl.test.pin.Mail", ""),
        kind("tl.test.pin.Old", "")
    );
    let [new, old] =
        [new, old].map(|toml| tilo_surface_compile::compile(&toml).expect("a surface"));
    let dir = tempfile::tempdir().unwrap();
    let (key, cert) = super::hosting_device();
    let server = super::test_host(dir.path(), &key, &cert).await;
    let workspaces = server.workspaces();
    workspaces.set_member_device(std::sync::Arc::new(crate::workspaces::MemberDevice {
        cert: cert.clone(),
        signer: std::sync::Arc::new(key.clone()),
    }));
    // This device runs the new version; a member sent the old one.
    workspaces.declare_package_surface(APP, new.as_bytes());
    assert!(crate::surfaces::keep(
        &blake3::hash(old.as_bytes()).to_hex(),
        old.as_bytes()
    ));
    let mut runs = Vec::new();
    for surface in [Some(&new), Some(&old), None] {
        let workspace = workspaces.create("Pinned").await.unwrap().workspace;
        if let Some(surface) = surface {
            let release = tilo_peer_state::workspace_membership::AppRelease {
                app: APP.into(),
                surface: blake3::hash(surface.as_bytes()).to_hex().to_string(),
                ..tilo_peer_state::workspace_membership::AppRelease::default()
            };
            let installed = tilo_peer_state::InstalledApp {
                release,
                installed_by: hex::encode(cert.user_public_key),
                installed_at_ns: 1,
            };
            workspaces
                .write_app_records(&workspace, vec![(APP.into(), Some(installed))], false)
                .await
                .unwrap();
        }
        runs.push(workspace);
    }
    let put = |kind: &str, fields: [(&str, &str); 2], id: &str| Command::Put {
        kind: kind.to_owned(),
        id: id.to_owned(),
        resource: Resource {
            readers: "*".to_owned(),
            parent: None,
            order: None,
            fields: fields
                .into_iter()
                .map(|(field, value)| (field.to_owned(), Cell::One(Value::Text(value.into()))))
                .collect(),
            read: None,
        },
        stamp: Stamp {
            verb: "send".to_owned(),
            invoker: "ada".to_owned(),
            invocation: id.to_owned(),
            ..Stamp::default()
        },
    };
    let queued = || {
        put(
            "tilolang.effect",
            [("app", APP), ("capability", "smtp.send")],
            "queued",
        )
    };
    let itself = tilo_broker_core::services::DeviceSelf::of_the_device_key(
        ed25519_dalek::SigningKey::from_bytes(&[0; 32]),
    );
    let write = |at: usize, command| {
        workspaces.own_resource_command(&itself, &runs[at], APP, command, Vec::new())
    };
    // A member's queued effect, judged as the workspace takes a member's write in.
    let judged = async |at: usize| {
        let state = workspaces.workspace(&runs[at]).await.unwrap();
        let mut hosted = state.lock().await;
        let mut store = workspaces.store_of(&mut hosted);
        let written = wire::draft(&mut store, queued()).expect("the effect is drafted");
        store.check_batch(&written, [7; 32])
    };
    judged(0)
        .await
        .expect("the version that declares the effect queues it");
    let refused = judged(1)
        .await
        .expect_err("the old version declares no such effect");
    assert!(
        format!("{refused:?}").contains("outside capability"),
        "{refused:?}"
    );
    judged(2)
        .await
        .expect_err("a workspace that runs no version declares none of it");
    let old_kind = || put("tl.test.pin.Old", [("title", "t"), ("title", "t")], "old");
    write(1, old_kind())
        .await
        .expect("the old version's own type is declared where it runs");
    write(0, old_kind())
        .await
        .expect_err("the new version declares no old type");
    write(2, old_kind())
        .await
        .expect_err("a workspace that runs no version declares none of it");
    server.shutdown().await;
}

/// A kind an outside service keeps in step (`imap.message`), the only kind the origin's write
/// lands in, and its first text field.
fn origin_text(store: &Store, surfaces: &Surfaces) -> (String, String) {
    surfaces
        .resources()
        .into_iter()
        .map(|(_, surface)| surface)
        .filter_map(|surface| store.schema().get(&surface.kind).cloned())
        .filter(|ty| ty.origin.is_some())
        .find_map(|ty| {
            ty.fields
                .iter()
                .find(|field| {
                    field.value == tilo_resource_store::Expected::Text
                        && field.kind == tilo_resource_store::FieldKind::Scalar
                })
                .map(|field| (ty.name.clone(), field.name.clone()))
        })
        .expect("an app the workspace ships keeps a kind an outside service keeps in step")
}

/// The platform's own writes on a record the store declares: a queued outside effect handed
/// over and each verb no app declares, which every schema has as it has the move, on the record
/// an outside effect waits in; and the origin's write on a kind an outside service keeps, never
/// on the effect's.
fn platform_writes_land(store: &mut Store, surfaces: &Surfaces) {
    // A record of `kind` with its first text field, as the platform's write `verb` puts it.
    let text_field = |surface: &tilo_actions::surface::Surface| {
        surface
            .fields
            .iter()
            .find(|field| matches!(&field.ty, FieldType::Text) && !field.path.contains('.'))
            .map(|field| field.path.clone())
    };
    let effect = surfaces
        .resources()
        .into_iter()
        .map(|(_, surface)| surface)
        .find(|surface| surface.kind == EFFECT)
        .expect("every app's surface declares the record an outside effect waits in");
    let effect_field = text_field(&effect).expect("a queued effect holds text");
    let (origin_kind, origin_field) = origin_text(store, surfaces);
    let author = [7; 32];
    let check = |store: &mut Store, kind: &str, field: &str, verb: &str, id: String| {
        let written = wire::draft(
            store,
            Command::Put {
                kind: kind.to_owned(),
                id: id.clone(),
                resource: Resource {
                    readers: String::new(),
                    parent: None,
                    order: None,
                    fields: BTreeMap::from([(
                        field.to_owned(),
                        Cell::One(Value::Text("walk".into())),
                    )]),
                    read: None,
                },
                stamp: Stamp {
                    verb: verb.to_owned(),
                    invoker: "ada".to_owned(),
                    invocation: id,
                    ..Stamp::default()
                },
            },
        )
        .unwrap_or_else(|refused| panic!("{verb} writes a declared record: {refused}"));
        store.check_batch(&written, author)
    };
    let carries = |store: &mut Store, kind: &str, field: &str, verb: &str, id: String| {
        check(store, kind, field, verb, id)
            .unwrap_or_else(|refused| panic!("{verb} on {kind} is refused: {refused:?}"));
    };
    carries(store, EFFECT, &effect_field, "$send", "queued-1".to_owned());
    carries(
        store,
        &origin_kind,
        &origin_field,
        tilo_resource_store::ORIGIN_VERB,
        "origin-1".to_owned(),
    );
    assert!(
        check(
            store,
            EFFECT,
            &effect_field,
            tilo_resource_store::ORIGIN_VERB,
            "origin-2".to_owned(),
        )
        .is_err(),
        "the origin's write never lands in a kind no outside service keeps"
    );
    for (index, verb) in tilo_resource_store::PLATFORM_VERBS.iter().enumerate() {
        // A restore from history says the version it writes back, and this one names none.
        if *verb == Stamp::RESTORE_VERSION_VERB {
            let refused = check(
                store,
                EFFECT,
                &effect_field,
                verb,
                format!("platform-{index}"),
            );
            assert!(
                format!("{refused:?}").contains("restores no version"),
                "{verb} naming no version is refused: {refused:?}"
            );
            continue;
        }
        carries(
            store,
            EFFECT,
            &effect_field,
            verb,
            format!("platform-{index}"),
        );
    }
}
