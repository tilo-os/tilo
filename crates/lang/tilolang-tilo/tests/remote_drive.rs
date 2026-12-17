//! Remote using another of the person's devices from here: until the workspace lets it, its page
//! asks through the system's own question, by calling the access root's `set-drive`, and once the
//! grant is there the page says what Remote may do.

use crate::fixtures::{Sent, button, texts};
use tilolang::IdsLock;
use tilolang_runtime::delegate::Invocation;
use tilolang_tilo::host::Host;
use tilolang_tilo::runtime::{Actor, ResourceRef, Value, ViewInstance};

const SOURCE: &str = include_str!("../../../../apps/tl/remote/app.tl");
const IDS: &str = include_str!("../../../../apps/tl/remote/app.ids");
const APP: &str = "so.tilo.remote";
/// The other device, by its key.
const DESKTOP: &str = "0202020202020202020202020202020202020202020202020202020202020202";

use crate::common::ada as me;

/// What the session publishes of the person's devices: this laptop and their desktop.
fn devices() -> String {
    serde_json::json!({
        "devices": [
            {"id": "01".repeat(32), "label": "Ada's laptop", "online": true, "nearby": false,
             "local": true, "display": true, "wakeable": false, "audio_output": true,
             "seen_ms": 1_760_003_600_000_i64, "storage": []},
            {"id": DESKTOP, "label": "Ada's desktop", "online": true, "nearby": true,
             "local": false, "display": true, "wakeable": true, "audio_output": false,
             "seen_ms": 1_760_003_000_000_i64, "storage": []},
        ],
        "access": [], "playing": null, "chosen": null, "sounds": [], "routes": [], "asks": [],
        "signed_in": true, "workspaces": [{"key": "w1", "name": "Studio"}], "refused": "",
    })
    .to_string()
}

/// What the session publishes of the workspace in front's access, with `drives` its device grants.
fn access(drives: serde_json::Value) -> String {
    serde_json::json!({
        "known": true, "workspaces": [], "outside": [], "drives": drives, "shares": [],
        "governance": {
            "workspace": "w1", "name": "Studio", "you": "ada", "owner": "ada",
            "can_govern": true, "can_administer": true, "can_rename": true, "can_invite": true,
            "can_grant": true, "can_transfer": true,
            "roles": [], "custom_roles": [], "people": [], "holders": [],
            "subjects": [], "permissions": [], "expiries": [],
            "sole_member": true, "leavable": false, "deletable": false,
        },
        "defaults": null, "documents": null, "agent_answers": [], "emoji": null,
    })
    .to_string()
}

/// Remote as it ships, with the person's desktop saved, its device grants `drives`; and the
/// calls it sends the session.
fn remote(drives: serde_json::Value) -> (Host, ResourceRef, Sent) {
    let host = Host::new(me(), || None).expect("a host");
    let metas = tilolang_tilo::platform::platform_packages().expect("the platform's packages read");
    for meta in metas
        .iter()
        .filter(|meta| meta.app != tilolang::ACTIONS_APP)
    {
        host.runtime()
            .load_foreign(meta.clone())
            .expect("the platform is loaded");
    }
    let ids = IdsLock::parse(IDS).expect("the app's ids parse");
    let compiled = tilolang::compile_package(SOURCE, &ids, &metas)
        .unwrap_or_else(|diagnostics| panic!("{diagnostics:#?}"));
    let package = host.load_compiled(&compiled).expect("the app loads");
    let root = host
        .runtime()
        .create_root("Remote")
        .expect("the app's root");
    publish(&host, drives);
    let saved = save_desktop(&host, &package.meta, &root);
    let sent = Sent::default();
    host.runtime().set_foreign_invoker(sent.clone());
    (host, saved, sent)
}

/// What the session publishes to `host`: the person's devices, and the workspace's access with
/// `drives` its device grants.
fn publish(host: &Host, drives: serde_json::Value) {
    let reading = |id: &str, ty: &str, json: String| {
        host.runtime()
            .set_reading(
                &ResourceRef::parse_id(id, ty.to_owned()).expect("a resource id"),
                &json,
            )
            .expect("the reading is set");
    };
    reading("session:devices", "so.tilo.device#Devices", devices());
    reading("workspace/access", "tilo.workspace#Access", access(drives));
}

/// The person's desktop, saved in Remote's root `root` as a connection to another of their Tilo
/// devices, through Remote's own action.
fn save_desktop(host: &Host, meta: &tilolang::PackageMeta, root: &ResourceRef) -> ResourceRef {
    let add = meta
        .actions
        .iter()
        .find(|action| action.name == "add_connection")
        .expect("Remote saves connections")
        .id
        .clone();
    match host.runtime().invoke_action(
        &me(),
        (
            add.as_str(),
            vec![
                Value::resource(root),
                Value::text("Desktop"),
                Value::text(DESKTOP),
                Value::Enum(tilo_kind(meta)),
            ],
        ),
    ) {
        Ok(tilolang_runtime::InvokeOutcome::Done(Value::Ref(saved))) => (*saved.target).clone(),
        other => panic!("the desktop is saved: {other:?}"),
    }
}

/// The connection kind of another of the person's Tilo devices, as Remote declares it.
fn tilo_kind(meta: &tilolang::PackageMeta) -> tilolang_runtime::value::EnumValue {
    let declared = meta
        .enums
        .iter()
        .find(|declared| declared.name == "ConnectionKind")
        .expect("ConnectionKind");
    tilolang_runtime::value::EnumValue {
        ty: declared.id.clone(),
        variant: declared
            .variants
            .iter()
            .find(|variant| variant.name == "tilo")
            .expect("the tilo case")
            .id
            .clone(),
        fields: std::collections::BTreeMap::new(),
    }
}

/// Remote's part of the device page that says what it may do there.
fn drive_section(host: &Host, desktop: &ResourceRef) -> ViewInstance {
    let id = host
        .package(APP)
        .expect("Remote is loaded")
        .meta
        .views
        .iter()
        .find(|view| view.name == "drive_section")
        .expect("the section is declared")
        .id
        .clone();
    let mut view = host
        .runtime()
        .open_view(&me(), &id, vec![Value::resource(desktop)])
        .expect("the section opens");
    view.poll_patches().expect("the section draws");
    view
}

/// Before the workspace lets it, Remote asks through the access root's own action, naming
/// itself, the device and every kind of action; nothing else is sent.
#[test]
fn remote_asks_to_use_a_device_through_the_access_root() {
    let (host, desktop, sent) = remote(serde_json::json!([]));
    let view = drive_section(&host, &desktop);
    let said = texts(&view).join(" | ");
    assert!(said.contains("only once you allow it"), "{said}");
    let ask = button(view.tree(), "Use this device from here");
    view.fire(&ask, "press").expect("the press asks");
    let calls = sent.all();
    let [
        Invocation::Action {
            app,
            name,
            target,
            args,
            ..
        },
    ] = calls.as_slice()
    else {
        panic!("one call of the access root: {calls:?}");
    };
    assert_eq!(
        (app.as_str(), name.as_str()),
        ("tilo.workspace", "set-drive")
    );
    assert_eq!(
        target.as_ref().map(ResourceRef::id_string),
        Some("workspace/access".to_owned())
    );
    let argument = |name: &str| {
        args.iter()
            .find(|(named, _)| named.as_str() == name)
            .map_or_else(
                || panic!("`{name}` is an argument: {args:?}"),
                |(_, value)| value.clone(),
            )
    };
    assert_eq!(argument("workspace"), Value::text("w1"));
    assert_eq!(argument("app"), Value::text(APP));
    assert_eq!(argument("device"), Value::text(DESKTOP));
    assert_eq!(argument("kinds"), Value::text("all"));
    assert_eq!(argument("allowed"), Value::Bool(true));
}

/// Once the grant is there, the page says what it lets Remote do and asks nothing.
#[test]
fn a_granted_device_says_what_remote_may_do_there() {
    let (host, desktop, sent) = remote(serde_json::json!([{
        "id": format!("device-drive:{APP}:{DESKTOP}"), "workspace": "w1",
        "workspace_name": "Studio", "app": APP, "name": "Remote Desktop", "device": DESKTOP,
        "kinds": "all", "can_change": true,
    }]));
    let view = drive_section(&host, &desktop);
    let said = texts(&view).join(" | ");
    assert!(said.contains("Use its apps"), "{said}");
    assert!(
        view.tree().of_kind("ui.Button").is_empty(),
        "nothing to ask once it may: {said}"
    );
    assert!(sent.all().is_empty());
}

/// Remote's window on a device it may use, as the window draws it: the page says what Remote may
/// do there in words a person reads, not an empty line where they should stand.
#[cfg(target_os = "linux")]
#[test]
fn the_window_draws_what_remote_may_do_on_a_granted_device() {
    use tilo_render_protocol::patch::ResourceRef as Shown;

    const SIZE: (u32, u32) = (1280, 800);
    let (mut instance, mut harness) = crate::common::opened_window(
        APP,
        |host| {
            host.load_builtin(SOURCE, IDS).expect("the Remote package");
            0
        },
        SIZE,
    );
    let host = instance.host().expect("the host");
    publish(
        &host,
        serde_json::json!([{
            "id": format!("device-drive:{APP}:{DESKTOP}"), "workspace": "w1",
            "workspace_name": "Studio", "app": APP, "name": "Remote Desktop", "device": DESKTOP,
            "kinds": "all", "can_change": true,
        }]),
    );
    let package = host.package(APP).expect("Remote is loaded");
    let root = host.root_of(APP).expect("Remote's root");
    let desktop = save_desktop(&host, &package.meta, &root);
    let page = package
        .meta
        .views
        .iter()
        .find(|view| view.name == "connection_page")
        .expect("a connection's page is declared")
        .id
        .clone();
    instance.update();
    instance.open_with(
        &Shown {
            id: desktop.id_string(),
            ty: desktop.ty,
        },
        &page,
    );
    crate::common::exchange_driver(&mut instance, &mut harness, 24);
    let drawn = crate::common::drawn_names(&harness);
    assert!(
        drawn
            .iter()
            .any(|(label, value)| label == "Remote may" && value.as_deref() == Some("Use its apps")),
        "the page draws what Remote may do there: {drawn:?}"
    );
    crate::common::window_shots(&mut instance, &mut harness, SIZE, "remote-device-granted");
}
