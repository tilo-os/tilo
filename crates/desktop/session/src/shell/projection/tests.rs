#![allow(
    clippy::unwrap_used,
    reason = "the shell package and its test records must load"
)]

use std::rc::Rc;
use std::sync::Arc;

use tilo_resource_store::LocalPort;
use tilolang_tilo::host::Host;
use tilolang_tilo::origin::OriginCx;
use tilolang_tilo::resources::ResourceStore;
use tilolang_tilo::runtime::{Actor, ResourceRef, Value, ids::MemberId};
use tilolang_tilo::shell::{SHELL_APP, compile, make_roots, root_setting};
use tilolang_tilo::tilolang::Compiled;

use crate::shell::part::{
    LayoutPlaceReading, LayoutReading, LayoutRowReading, LayoutStripReading,
    LayoutWorkspaceReading, SESSION_APP, SessionLink, session_package,
};
use crate::shell::surface_host::load_platform_packages;

fn display(packages: &[Compiled], record: ResourceStore) -> Host {
    let host = Host::open(record, Actor::from(MemberId::person("ada")), None, || None).unwrap();
    load_platform_packages(&host, &[SESSION_APP], true);
    host.runtime()
        .load_foreign(session_package().unwrap())
        .unwrap();
    host.load_compiled(packages.last().unwrap()).unwrap();
    make_roots(SHELL_APP, &host).unwrap();
    host
}

fn write(link: &SessionLink, host: &Host) -> bool {
    let waker: tilolang_tilo::background::Waker = Arc::new(|| {});
    link.write_layout(&OriginCx {
        host,
        app: SHELL_APP,
        waker: &waker,
        now: "2026-01-01T00:00:00Z".into(),
    })
}

/// A single shared place with the same keys on both devices. The window's
/// actual presentation can differ between devices and over time.
fn show(link: &SessionLink, host: &Host, name: &str) {
    assert!(link.publish_layout(LayoutReading {
        front: "11".into(),
        workspaces: vec![LayoutWorkspaceReading {
            key: "home".into(),
            current: true,
            ..Default::default()
        }],
        rows: vec![LayoutRowReading {
            key: "1".into(),
            workspace: "home".into(),
            current: true,
            shown_on: vec![0],
            ..Default::default()
        }],
        strips: vec![LayoutStripReading {
            key: "11".into(),
            row: "1".into(),
            workspace: "home".into(),
            active: "101".into(),
            maximized: true,
            ..Default::default()
        }],
        places: vec![LayoutPlaceReading {
            key: "101".into(),
            strip: "11".into(),
            name: name.into(),
            ..Default::default()
        }],
        ..Default::default()
    }));
    assert!(write(link, host));
}

fn records(host: &Host, name: &str) -> Vec<ResourceRef> {
    let meta = &host.package(SHELL_APP).unwrap().meta;
    let ty = meta.types.iter().find(|ty| ty.name == name).unwrap();
    host.store()
        .resources_of(&ty.id)
        .unwrap()
        .into_iter()
        .map(|id| ResourceRef::parse_id(&id, ty.id.clone()).unwrap())
        .collect()
}

fn check_place(host: &Host, name: &str) {
    for ty in ["LayoutRow", "LayoutStrip", "LayoutPlace"] {
        assert_eq!(records(host, ty).len(), 1, "{name}: {ty}");
    }
    let place = records(host, "LayoutPlace").pop().unwrap();
    assert_eq!(
        host.runtime().read(&place, "name").unwrap(),
        Value::text(name)
    );
}

#[test]
fn two_devices_share_shell_settings_but_only_displays_on_one_device_share_a_layout() {
    let packages = compile().unwrap();
    let workspace = Rc::new(LocalPort::in_memory());
    let saved = || display(&packages, ResourceStore::new(workspace.clone()));
    let login = || super::store(&packages, workspace.clone());

    // A shell released before the change wrote its reading into the person's
    // workspace. Keep that document intact, even on the next session's first read.
    let old = saved();
    show(&SessionLink::default(), &old, "Previous session");
    check_place(&old, "Previous session");
    let heads = || {
        workspace
            .documents()
            .into_iter()
            .map(|id| (workspace.heads(&id), id))
            .collect::<Vec<_>>()
    };
    let before = heads();

    let laptop = SessionLink::default();
    let record = login();
    let main = display(&packages, record.clone());
    let second = display(&packages, record);
    let tablet = display(&packages, login());
    assert!(records(&main, "LayoutStrip").is_empty());
    assert_eq!(
        root_setting(SHELL_APP, &main, "front").unwrap(),
        Some(serde_json::json!(""))
    );
    show(&laptop, &main, "Article");
    assert!(!write(&laptop, &second));
    show(&SessionLink::default(), &tablet, "Other page");
    check_place(&main, "Article");
    check_place(&second, "Article");
    check_place(&tablet, "Other page");
    show(&laptop, &second, "Later article");
    // A workspace change invalidates every cached read. Both sessions must
    // still read their own places, even if the old projection is still stored.
    for host in [&main, &tablet] {
        host.store().port().moved();
        host.store().moved();
    }
    check_place(&main, "Later article");
    check_place(&tablet, "Other page");
    assert_eq!(heads(), before, "no write to any workspace document");

    // A regular edit made in this shell is still there after signing in again.
    let meta = &main.package(SHELL_APP).unwrap().meta;
    let action = meta
        .actions
        .iter()
        .find(|action| action.name == "show_style")
        .unwrap();
    let viewing = records(&main, "Viewing").pop().unwrap();
    let style = "so.tilo.shell:frames";
    main.runtime()
        .invoke_action(
            main.viewer(),
            (
                action.id.as_str(),
                vec![Value::resource(&viewing), Value::text(style)],
            ),
        )
        .unwrap();
    let fresh = display(&packages, login());
    assert_eq!(
        root_setting(SHELL_APP, &fresh, "style").unwrap(),
        Some(serde_json::json!(style))
    );
    assert!(records(&fresh, "LayoutRow").is_empty());
    show(&SessionLink::default(), &fresh, "New session");
    check_place(&fresh, "New session");
    check_place(&tablet, "Other page");
    check_place(&saved(), "Previous session");
}
