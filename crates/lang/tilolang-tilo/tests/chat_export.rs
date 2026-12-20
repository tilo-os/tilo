//! Export is the system's, on every resource's menu, beside Copy link: no app writes its own.
//! Choosing it saves the resource as a file where the person says. A Chat conversation saves as
//! the Markdown Chat says it exports as (its messages in order, each under who wrote it and
//! when), a note in Notes as the Markdown format it publishes, and a resource that holds no
//! document, a voice channel, as everything it holds in JSON.

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::rc::Rc;

use crate::fixtures::rich;
use crate::fixtures::target;
use crate::window_reads::tell;
use crate::window_reads::told;
use tilo_render_protocol::patch::local::{End, pair};
use tilo_render_protocol::patch::{Level, ToApp};
use tilolang_runtime::blob::{FileValue, SaveRequest};
use tilolang_runtime::value::ResourceRef;
use tilolang_runtime::{Actor, InvokeOutcome, UiNode, Value};
use tilolang_tilo::background::Waker;
use tilolang_tilo::host::{Host, RootView};
use tilolang_tilo::instance::{Config, Instance, Mode, Platform};
use tilolang_tilo::runtime::ids::MemberId;

const CHAT_APP: &str = "so.tilo.chat";
const NOTES_APP: &str = "so.tilo.notes";
use crate::common::{ExportDevice as Device, SavedExport as Saved, instance_call_as as call};

/// Ada's window of `app` on a device running `packages`.
fn window(
    app: &str,
    packages: &'static [(&'static str, &'static str)],
) -> (Instance, End, Rc<Device>) {
    Device::open_window(app, packages)
}

/// Whether `node` presents `item`.
fn presents(node: &UiNode, item: &ResourceRef) -> bool {
    matches!(
        node.props.get("item"),
        Some(Value::Ref(r)) if r.target.id_string() == item.id_string()
    )
}

/// The menu of the node presenting `item` under `node`: its commands' labels, and the key of
/// the one labelled `label`.
fn menu_on(node: &UiNode, item: &ResourceRef, label: &str) -> Option<(Vec<String>, String)> {
    if presents(node, item) {
        let commands = node.of_kind("ui.MenuItem");
        let key = commands
            .iter()
            .find(|command| command.props.get("label") == Some(&Value::text(label)))?
            .key
            .clone();
        let labels = commands
            .iter()
            .filter_map(|command| command.props.get("label")?.as_text().map(str::to_owned))
            .collect();
        return Some((labels, key));
    }
    node.children
        .iter()
        .find_map(|child| menu_on(child, item, label))
}

/// The menu of the row or place presenting `item`, opened as the person opens it at whichever
/// level shows it, its rows asked for as the window asks: the level, the commands' labels, and
/// the key of the one labelled `label`.
fn open_menu(
    instance: &mut Instance,
    far: &mut End,
    item: &ResourceRef,
    label: &str,
) -> (Level, Vec<String>, String) {
    find_menu(instance, far, item, label)
        .unwrap_or_else(|| panic!("no menu of {} offers {label}", item.id_string()))
}

/// [`open_menu`], `None` where the window shows no menu of `item` that offers `label`.
fn find_menu(
    instance: &mut Instance,
    far: &mut End,
    item: &ResourceRef,
    label: &str,
) -> Option<(Level, Vec<String>, String)> {
    for level in [Level::Detail, Level::Root] {
        let Some(view) = instance.view(level) else {
            continue;
        };
        let tree = view.borrow().tree().clone();
        if let Some((labels, key)) = menu_on(&tree, item, label) {
            return Some((level, labels, key));
        }
        let lists: Vec<String> = ["ui.VirtualList", "ui.TreeView", "list"]
            .iter()
            .flat_map(|kind| tree.of_kind(kind).into_iter().map(|list| list.key.clone()))
            .collect();
        for list in lists {
            let len = view.borrow().list_len(&list).unwrap_or(0);
            for index in 0..len {
                let Some(row) = view.borrow().row_key(&list, index) else {
                    continue;
                };
                tell(
                    instance,
                    far,
                    ToApp::Rows {
                        level,
                        list: list.clone(),
                        start: 0,
                        end: u32::try_from(len).unwrap(),
                        open: None,
                        menu: Some(row),
                        store: 1,
                    },
                );
                let built = view.borrow_mut().row(&list, index).unwrap().cloned();
                if let Some((labels, key)) = built.and_then(|row| menu_on(&row, item, label)) {
                    return Some((level, labels, key));
                }
            }
        }
    }
    None
}

/// Choose Export… on the menu of `item`, and read back the one file it saved and the menu's
/// commands.
fn export(
    instance: &mut Instance,
    far: &mut End,
    device: &Device,
    item: &ResourceRef,
) -> (Saved, Vec<String>) {
    let (level, menu, key) = open_menu(instance, far, item, "Export…");
    assert_eq!(
        menu.iter()
            .rev()
            .take(2)
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["Copy link", "Export…"],
        "the system's commands close the menu, after the app's own: {menu:?}"
    );
    assert_eq!(
        menu.iter().filter(|label| *label == "Export…").count(),
        1,
        "the system's Export stands once: {menu:?}"
    );
    told(far);
    tell(
        instance,
        far,
        ToApp::Fire {
            level,
            key,
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        },
    );
    let mut saved = device.saved.borrow_mut();
    assert_eq!(saved.len(), 1, "one file is saved: {saved:?}");
    (saved.pop().unwrap(), menu)
}

/// Choose the format `format` the system's Export… lists on the menu of `item`, and read back
/// the one file it saved and the menu's commands.
fn export_format(
    instance: &mut Instance,
    far: &mut End,
    device: &Device,
    item: &ResourceRef,
    format: &str,
) -> (Saved, Vec<String>) {
    let (saved, menu) = choose_format(instance, far, device, item, format);
    let mut saved = saved;
    assert_eq!(saved.len(), 1, "one file is saved: {saved:?}");
    (saved.pop().unwrap(), menu)
}

/// Choose the format `format` on the menu of `item`, and read back every file it saved, none
/// included, and the menu's commands.
fn choose_format(
    instance: &mut Instance,
    far: &mut End,
    device: &Device,
    item: &ResourceRef,
    format: &str,
) -> (Vec<Saved>, Vec<String>) {
    let (level, menu, key) = open_menu(instance, far, item, format);
    told(far);
    tell(
        instance,
        far,
        ToApp::Fire {
            level,
            key,
            event: "choose".to_owned(),
            value: None,
            gesture: None,
        },
    );
    let saved = device.saved.borrow_mut().drain(..).collect();
    (saved, menu)
}

#[test]
fn a_channels_menu_exports_its_messages_as_markdown_in_order() {
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::CHAT];
    let (mut instance, mut far, device) = window(CHAT_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let all = Value::resource(&host.root_of(CHAT_APP).unwrap());
    let design = call(
        &instance,
        CHAT_APP,
        "ada",
        "new_channel",
        vec![all, Value::text("design")],
    );
    let _ = call(
        &instance,
        CHAT_APP,
        "ben",
        "send",
        vec![design.clone(), rich("Shipping at four.")],
    );
    let _ = call(
        &instance,
        CHAT_APP,
        "ada",
        "send",
        vec![design.clone(), rich("Two lines:\nthis one too.")],
    );
    let _ = call(
        &instance,
        CHAT_APP,
        "ada",
        "relay",
        vec![
            design.clone(),
            rich("Morning."),
            Value::text("Robin"),
            Value::text("Discord"),
        ],
    );
    instance.update();
    let (file, menu) = export_format(
        &mut instance,
        &mut far,
        &device,
        &target(&design),
        "Markdown",
    );
    assert!(
        !menu
            .iter()
            .any(|label| label.contains("Export") && label != "Markdown"),
        "Chat publishes its one format and keeps no export of its own beside it: {menu:?}"
    );
    assert_eq!(file.name, "design.md");
    assert_eq!(file.media, "text/markdown");
    let text = file.content;
    assert!(text.starts_with("# #design\n\n"), "{text}");
    // Each message opens its own line, in the order they were said, under the name it shows
    // with and the time it was written; a message's later lines stand indented under it.
    let opens: Vec<&str> = text.lines().filter(|line| line.starts_with("- ")).collect();
    assert_eq!(opens.len(), 3, "{text}");
    let at = "(2026-";
    assert!(
        opens[0].starts_with(&format!("- **ben** {at}"))
            && opens[0].ends_with("): Shipping at four."),
        "{text}"
    );
    assert!(
        opens[1].starts_with(&format!("- **ada** {at}")) && opens[1].ends_with("): Two lines:"),
        "the person exporting is named as anyone else is, in a file they hand on: {text}"
    );
    assert!(text.contains("\n  this one too.\n"), "{text}");
    assert!(
        opens[2].starts_with("- **Robin**") && opens[2].ends_with(": Morning."),
        "a relayed message stands under the name it was written with elsewhere: {text}"
    );
}

/// What Chat's `export_markdown` answers when called through the action API on the conversation
/// `address` as `acting`: the address resolved among what the host publishes, its action built
/// and run as any API caller's is.
fn api_export(
    host: &Host,
    acting: &tilo_actions::Acting,
    address: &str,
) -> Result<tilo_actions::EncodedAction, tilo_actions::api::ApiError> {
    let caller =
        tilolang_tilo::publish::Caller::from(&tilo_actions::ActionInvoker::admitted(acting));
    let planner: std::sync::Arc<dyn tilolang_tilo::publish::Planner> =
        std::sync::Arc::new(host.handle().with_caller(move || Some(caller.clone())));
    let resources: Vec<tilo_actions::ResourceSpec> =
        tilolang_tilo::publish::Publications::new(host)
            .addressed(host, &planner, address)
            .map(Rc::unwrap_or_clone)
            .into_iter()
            .collect();
    tilo_actions::api::encode_json(
        &resources,
        &tilo_actions::ActionAddress::new(address.to_owned(), "export_markdown".to_owned()),
        &serde_json::Map::new(),
    )
}

/// That the API answers `acting`'s `export_markdown` on `address` exactly as on a well-formed
/// address that names nothing, and says nothing the conversation holds.
fn assert_answered_as_missing(host: &Host, acting: &tilo_actions::Acting, address: &str) {
    let mut absent = address.to_owned();
    let last = absent.pop();
    absent.push(if last == Some('0') { '1' } else { '0' });
    let answer = format!("{:?}", api_export(host, acting, address));
    let missing = format!("{:?}", api_export(host, acting, &absent)).replace(&absent, address);
    assert!(!answer.contains("4711"), "{answer}");
    assert_eq!(
        answer, missing,
        "the denied channel answers {acting:?} as a channel that is not there"
    );
}

/// A Deny naming Ada at `node` of Chat's tree, on a workspace where she is an editor: the access
/// her window decides by.
fn deny_ada_at(instance: &Instance, node: Option<tilo_action_policy::TreePath>) {
    use tilo_action_policy::{Answer, Grant, Grantee, MemberAccess, Role, WorkspacePolicy};
    let mut policy = WorkspacePolicy::new("workspace", "sol");
    policy.members.insert("ada".to_owned(), Role::Editor.into());
    policy.grants.extend(node.map(|node| {
        Grant::new(
            "ada-denied",
            Grantee::person("ada"),
            node,
            tilo_action_types::KindSet::ALL,
            Answer::Deny,
            Grantee::person("sol"),
        )
    }));
    instance.set_access(Rc::new(move || {
        Some(MemberAccess::person(policy.clone(), "ada"))
    }));
}

/// An export format an app declares is an action of that app, and it reads only what the
/// person may read: under a Deny naming Ada at a channel, the channel's "Markdown" saves nothing
/// for her, and the action API answers its `export_markdown` as it answers one on a channel that
/// was never there, called by her or by a Shortcut's run of hers. Before the Deny, both export
/// it; another channel she reads still exports, and she still writes in it.
#[test]
fn an_apps_export_format_saves_nothing_its_person_may_not_read() {
    use tilo_action_policy::TreePath;
    use tilolang_tilo::meta::MetaExt as _;
    const SECRET: &str = "The safe's code is 4711.";
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::CHAT];
    let (mut instance, mut far, device) = window(CHAT_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let root = host.root_of(CHAT_APP).unwrap();
    let design = call(
        &instance,
        CHAT_APP,
        "ada",
        "new_channel",
        vec![Value::resource(&root), Value::text("design")],
    );
    let _ = call(
        &instance,
        CHAT_APP,
        "ada",
        "send",
        vec![design.clone(), rich(SECRET)],
    );
    let design = target(&design);
    let general = call(
        &instance,
        CHAT_APP,
        "ada",
        "new_channel",
        vec![Value::resource(&root), Value::text("general")],
    );
    host.add_workspace_member(&Actor::from(MemberId::person("ada")))
        .expect("Ada is in the workspace");
    let package = host.package(CHAT_APP).expect("the package");
    let node_of = |at: &ResourceRef| {
        let kind = package
            .meta
            .types
            .iter()
            .find(|declared| declared.id == at.ty)
            .map(|declared| package.meta.kind_of(&declared.name))
            .expect("the type is declared");
        TreePath::workspace("workspace")
            .app(CHAT_APP)
            .kind(kind)
            .resource(at.id_string())
    };
    let address = format!("tl:{CHAT_APP}:{}", design.id_string());
    let callers = [
        tilo_actions::Acting::person("ada"),
        tilo_actions::Acting::automation("tidy-up").acting_for(tilo_actions::Acting::person("ada")),
    ];

    deny_ada_at(&instance, None);
    instance.update();
    let (saved, _) = choose_format(&mut instance, &mut far, &device, &design, "Markdown");
    assert!(
        saved.len() == 1 && saved[0].content.contains(SECRET),
        "an editor exports the channel: {saved:?}"
    );
    for acting in &callers {
        let exported = api_export(&host, acting, &address);
        assert!(
            exported.is_ok(),
            "the API exports it for {acting:?}: {exported:?}"
        );
    }

    deny_ada_at(&instance, Some(node_of(&design)));
    instance.update();
    assert!(
        find_menu(&mut instance, &mut far, &design, "Export…").is_none(),
        "her window offers no menu of the channel denied to her, as of one not there"
    );
    for acting in &callers {
        assert_answered_as_missing(&host, acting, &address);
    }

    let _ = call(
        &instance,
        CHAT_APP,
        "ada",
        "send",
        vec![general.clone(), rich("Lunch at one.")],
    );
    instance.update();
    let (saved, _) = choose_format(
        &mut instance,
        &mut far,
        &device,
        &target(&general),
        "Markdown",
    );
    assert!(
        saved.len() == 1 && saved[0].content.contains("Lunch at one."),
        "a channel she reads still exports what she wrote in it: {saved:?}"
    );
}

#[test]
fn a_notes_menu_exports_its_body() {
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::DISCUSSION, crate::fixtures::NOTES];
    let (mut instance, mut far, device) = window(NOTES_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let notebook = Value::resource(&host.root_of(NOTES_APP).unwrap());
    let note = target(&call(
        &instance,
        NOTES_APP,
        "ada",
        "new_note",
        vec![
            notebook,
            Value::text("Plan"),
            Value::text("Buy **milk**.\n\nCall Ben."),
            Value::none(),
            Value::none(),
        ],
    ));
    instance.update();
    let (file, _menu) = export_format(&mut instance, &mut far, &device, &note, "Markdown, 1 note");
    assert_eq!(file.name, "Plan.md");
    assert_eq!(file.media, "text/markdown");
    assert!(
        file.content.starts_with("# Plan\n\n"),
        "the note's title heads its body: {}",
        file.content
    );
    assert!(
        file.content.contains("Buy **milk**.") && file.content.contains("Call Ben."),
        "the body keeps its marks: {}",
        file.content
    );
}

#[test]
fn a_resource_without_a_document_exports_what_it_holds_as_json() {
    static PACKAGES: &[(&str, &str)] = &[crate::fixtures::CHAT];
    let (mut instance, mut far, device) = window(CHAT_APP, PACKAGES);
    let host = instance.host().expect("the host");
    let all = Value::resource(&host.root_of(CHAT_APP).unwrap());
    let voice = target(&call(
        &instance,
        CHAT_APP,
        "ada",
        "new_voice_channel",
        vec![all, Value::text("Standup")],
    ));
    instance.update();
    let (file, _) = export(&mut instance, &mut far, &device, &voice);
    assert_eq!(file.name, "Standup.json");
    assert_eq!(file.media, "application/json");
    let read: serde_json::Value = serde_json::from_str(&file.content).expect("the export is JSON");
    assert_eq!(read["fields"]["name"], "Standup", "{read:#}");
    assert_eq!(
        read["item"],
        format!("tl:{CHAT_APP}:{}", voice.id_string()),
        "it names itself as the workspace publishes it: {read:#}"
    );
    assert_eq!(read["label"], "Standup", "{read:#}");
}
